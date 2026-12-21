//! The tables of the project's database, to look around in: their rows a page
//! at a time, the records around one, and the query behind each view. It
//! reads only, unless changes are allowed; more rows are a click away.

use crate::database::DatabaseView;
use crate::query::SqlCompletion;
use crate::sql::{SqlEvent, SqlView};
use crate::ui;
use crate::workspace::Workspace;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Editor, EditorState, GutterStyle, Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    table::{Column, ColumnSort, DataTable, TableDelegate, TableEvent, TableState},
    theme::ActiveTheme as _,
    Disableable as _, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_cli::db::Conn;
use proton_cli::explore::{self, Named, Page, Table, View};
use proton_cli::more;
use proton_core::schema::{Origin, Schema, Scope};
use proton_core::sql::Dialect;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// Rows of a table to fetch at a time, and of any other query at most.
const PAGE: usize = 200;
const MOST: usize = 1000;

pub enum ExplorerEvent {
    /// Hand the agent this task.
    Ask(String),
    /// Open the Database dialog.
    Settings,
}

impl EventEmitter<ExplorerEvent> for ExplorerView {}

/// What the middle shows: a table, by its tabs, or a page of its own.
#[derive(Clone, PartialEq)]
pub enum Place {
    Rows,
    Columns,
    Indexes,
    History,
    Migrations,
    Seeds,
    Advice,
}

type Act = fn(&mut ExplorerView, &mut Window, &mut Context<ExplorerView>);
type Shared = Arc<Mutex<Conn>>;
/// By table and column, how many records name the one in view.
type Around = Vec<(String, String, i64)>;

struct Record {
    row: usize,
    around: Option<Result<Around, String>>,
}

pub struct ExplorerView {
    workspace: Entity<Workspace>,
    database: Entity<DatabaseView>,
    pages: Entity<SqlView>,
    place: Place,
    /// There is no agent beside it to show the record with.
    pub alone: bool,
    /// The test fixtures in place of the database, once asked for.
    fixtures: Option<Shared>,
    on_fixtures: bool,
    tables: Arc<Vec<Table>>,
    /// The tables that are the app's, not the runtime's.
    ours: HashSet<String>,
    built_in: bool,
    /// The table in view.
    at: Option<String>,
    view: View,
    /// The rows are of a query of one's own.
    custom: bool,
    /// The views before this one.
    before: Vec<(String, View)>,
    editor: Entity<EditorState>,
    /// The query of the rows in view.
    given: String,
    names: Rc<std::cell::RefCell<Vec<String>>>,
    tables_like: Entity<InputState>,
    find: Entity<InputState>,
    grid: Entity<TableState<Grid>>,
    record: Option<Record>,
    error: Option<SharedString>,
    /// What came of the last change.
    note: SharedString,
    /// Counts what was asked for, so that a late answer is not shown.
    turn: u64,
    /// The state of the database that `tables` shows.
    seen: Option<(usize, u64)>,
    _load: Option<Task<()>>,
    _look: Option<Task<()>>,
    _around: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

/// The rows in view, as the grid draws them.
struct Grid {
    explorer: WeakEntity<ExplorerView>,
    columns: Vec<Column>,
    page: Page,
    names: HashMap<String, Named>,
    /// The table the rows are of.
    table: Option<Table>,
    loading: bool,
    /// The column last clicked with the right button.
    under: usize,
}

impl Grid {
    fn value(&self, row: usize, col: usize) -> Option<&String> {
        self.page.rows.get(row)?.get(col)?.as_ref()
    }

    /// The record a cell names, where it is one.
    fn named(&self, row: usize, col: usize) -> Option<(&String, &Named)> {
        let id = self.value(row, col)?;
        // Its own id is no way elsewhere.
        (self.page.columns.get(col)? != "id")
            .then(|| self.names.get(id))
            .flatten()
            .map(|n| (id, n))
    }

    fn shown(&self, row: usize, col: usize) -> String {
        match (self.named(row, col), self.value(row, col)) {
            (Some((id, n)), _) => n.label.clone().unwrap_or_else(|| explore::short(id)),
            (None, Some(v)) => {
                // One line of a long text, and a time to the second; the
                // record shows the rest.
                let line = explore::short(v);
                let line = line.split('\n').next().unwrap_or("");
                let most = match self.ty(col) {
                    t if t.starts_with("timestamp") => 19,
                    _ => 200,
                };
                line.chars().take(most).collect()
            }
            (None, None) => "NULL".into(),
        }
    }

    /// The type of a column, in a table.
    fn ty(&self, col: usize) -> &str {
        let of = self.table.as_ref().zip(self.page.columns.get(col));
        of.and_then(|(t, c)| t.column(c))
            .map_or("", |c| c.ty.as_str())
    }

    fn id(&self, row: usize) -> Option<&String> {
        let at = self.page.columns.iter().position(|c| c == "id")?;
        self.value(row, at)
    }

    /// Columns as wide as what the first rows hold.
    fn lay_out(&mut self, view: &View) {
        let table = self.table.is_some();
        let columns = self.page.columns.iter().enumerate().map(|(i, name)| {
            let longest = (0..self.page.rows.len().min(50))
                .map(|r| self.shown(r, i).chars().count())
                .chain([name.chars().count() + 4, kind(self.ty(i)).len() + 6])
                .max()
                .unwrap_or(0);
            let c = Column::new(name.clone(), name.clone())
                .width(px((longest as f32 * 7.6 + 28.).clamp(90., 300.)))
                .movable(false);
            let number = ["int", "real", "numeric", "double"];
            let c = match number.iter().any(|n| self.ty(i).contains(n)) {
                true => c.text_right(),
                false => c,
            };
            match &view.sort {
                _ if !table => c,
                Some((s, true)) if s == name => c.descending(),
                Some((s, false)) if s == name => c.ascending(),
                _ => c.sortable(),
            }
        });
        self.columns = columns.collect();
    }

    /// Do `work` on the explorer once the grid is done with this event.
    fn then(
        &self,
        window: &mut Window,
        cx: &mut App,
        work: impl FnOnce(&mut ExplorerView, &mut Window, &mut Context<ExplorerView>) + 'static,
    ) {
        let explorer = self.explorer.clone();
        window.defer(cx, move |window, cx| {
            let _ = explorer.update(cx, |v, cx| work(v, window, cx));
        });
    }
}

impl TableDelegate for Grid {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.page.rows.len()
    }

    fn column(&self, i: usize, _: &App) -> Column {
        self.columns[i].clone()
    }

    fn perform_sort(
        &mut self,
        i: usize,
        sort: ColumnSort,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        let name = self.columns[i].key.to_string();
        let sort = match sort {
            ColumnSort::Default => None,
            ColumnSort::Ascending => Some((name, false)),
            ColumnSort::Descending => Some((name, true)),
        };
        self.then(window, cx, |v, window, cx| {
            v.view.sort = sort;
            v.custom = false;
            v.load(window, cx);
        });
    }

    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let text = self.shown(row, col);
        let to = self
            .named(row, col)
            .map(|(id, n)| (n.table.clone(), id.clone()));
        let none = self.value(row, col).is_none();
        // One of a few, like a status, stands out.
        let choice = self.table.as_ref().zip(self.page.columns.get(col));
        let choice = !none && choice.is_some_and(|(t, c)| t.chosen(c));
        let cell = div()
            .id(("cell", row * 1000 + col))
            .size_full()
            .overflow_hidden()
            .text_sm()
            .whitespace_nowrap()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |t, _, _, _| t.delegate_mut().under = col),
            );
        match to {
            Some((table, id)) => cell.child(
                div()
                    .id(("to", row * 1000 + col))
                    .text_color(theme.link)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .child(text)
                    .on_click(cx.listener(move |t, _, window, cx| {
                        let (table, id) = (table.clone(), id.clone());
                        t.delegate().then(window, cx, move |v, window, cx| {
                            v.follow(&table, "id", id, window, cx)
                        });
                    })),
            ),
            None => cell
                .when(none, |d| {
                    d.italic().text_color(theme.muted_foreground.opacity(0.6))
                })
                .map(|d| match choice {
                    true => d.flex().items_center().child(ui::badge(text)),
                    false => d.child(text),
                }),
        }
    }

    fn render_th(
        &mut self,
        col: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let ty = Some(kind(self.ty(col))).filter(|t| !t.is_empty());
        let name = self.columns[col].name.clone();
        let of = self.table.as_ref().and_then(|t| t.column(&name));
        let key = match of {
            Some(c) if c.name == "id" => " · PK",
            Some(c) if c.to.is_some() => " · FK",
            _ => "",
        };
        div()
            .overflow_hidden()
            .whitespace_nowrap()
            .line_height(px(15.))
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(name))
            .children(ty.map(|t| {
                div()
                    .text_size(px(10.))
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(format!("{t}{key}"))
            }))
    }

    fn cell_text(&self, row: usize, col: usize, _: &App) -> String {
        self.value(row, col).cloned().unwrap_or_default()
    }

    fn context_menu(
        &mut self,
        row: usize,
        mut menu: PopupMenu,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let col = self.under;
        let Some(name) = self.page.columns.get(col).cloned() else {
            return menu;
        };
        let value = self.value(row, col).cloned();
        let explorer = self.explorer.clone();
        if self.table.is_some() {
            let shown: String = self.shown(row, col).chars().take(40).collect();
            let (explorer, name, value) = (explorer.clone(), name.clone(), value.clone());
            menu = menu.item(
                PopupMenuItem::new(format!("Only rows with {name} = {shown}")).on_click(
                    move |_, window, cx| {
                        let _ = explorer
                            .update(cx, |v, cx| v.only(name.clone(), value.clone(), window, cx));
                    },
                ),
            );
        }
        if let Some((id, n)) = self.named(row, col) {
            let (id, table) = (id.clone(), n.table.clone());
            menu = menu.item(PopupMenuItem::new(format!("Go to it in {table}")).on_click(
                move |_, window, cx| {
                    let _ =
                        explorer.update(cx, |v, cx| v.follow(&table, "id", id.clone(), window, cx));
                },
            ));
        }
        let record = self.page.columns.iter().zip(&self.page.rows[row]);
        let record: serde_json::Map<String, serde_json::Value> =
            record.map(|(c, v)| (c.clone(), v.clone().into())).collect();
        let copy = |label: String, text: String| {
            PopupMenuItem::new(label).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
            })
        };
        menu.separator()
            .item(copy(format!("Copy {name}"), value.unwrap_or_default()))
            .item(copy(
                "Copy the record as JSON".into(),
                serde_json::to_string_pretty(&record).unwrap_or_default(),
            ))
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .justify_center()
            .p_6()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(match (self.loading, self.page.changed) {
                (true, _) => "Loading…",
                (_, Some(_)) => "Done",
                _ => "No rows",
            })
    }

    fn has_more(&self, _: &App) -> bool {
        self.page.more && !self.loading && self.table.is_some()
    }

    fn load_more(&mut self, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        self.loading = true;
        self.then(window, cx, |v, _, cx| v.fetch(true, false, cx));
    }
}

/// The rows of a table with what tells them apart first, and what the
/// runtime keeps of them last.
fn arranged(page: Page, table: Option<&Table>) -> Page {
    let Some(label) = table.map(Table::label) else {
        return page;
    };
    let kept = ["revision", "created_at", "updated_at", "deleted_at"];
    let mut order: Vec<usize> = (0..page.columns.len()).collect();
    order.sort_by_key(|i| match page.columns[*i].as_str() {
        "id" => 0,
        c if Some(c) == label => 1,
        c if kept.contains(&c) => 3,
        _ => 2,
    });
    let pick = |r: &Vec<Option<String>>| order.iter().map(|i| r[*i].clone()).collect();
    Page {
        columns: order.iter().map(|i| page.columns[*i].clone()).collect(),
        rows: page.rows.iter().map(pick).collect(),
        ..page
    }
}

/// The tables that are the app's: those of its own models, the members, and
/// the ones these name directly.
fn ours(schema: &Schema, tables: &[Table]) -> HashSet<String> {
    let own: HashSet<&str> = (schema.models.values())
        .filter(|m| {
            matches!(m.origin, Origin::Project | Origin::Extended) || m.join || m.membership
        })
        .map(|m| m.table.as_str())
        .collect();
    let named = (tables.iter())
        .filter(|t| own.contains(t.name.as_str()))
        .flat_map(|t| t.columns.iter().filter_map(|c| c.to.as_deref()))
        .filter(|t| *t != "principals");
    own.iter().copied().chain(named).map(String::from).collect()
}

/// `3001` as `3,001`.
fn grouped(n: i64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl ExplorerView {
    pub fn new(
        workspace: Entity<Workspace>,
        pages: Entity<SqlView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let database = pages.read(cx).database.clone();
        let names = Rc::default();
        let editor = cx.new(|cx| {
            let mut e = EditorState::new(window, cx).soft_wrap(false);
            crate::syntax::install(&mut e, "sql", cx);
            e.lsp_mut().completion_provider = Some(Rc::new(SqlCompletion::new(Rc::clone(&names))));
            e
        });
        let tables_like = cx.new(|cx| InputState::new(window, cx).placeholder("Find a table"));
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Find text or #id"));
        let explorer = cx.weak_entity();
        let grid = cx.new(|cx| {
            let grid = Grid {
                explorer,
                columns: Vec::new(),
                page: Page::default(),
                names: HashMap::new(),
                table: None,
                loading: false,
                under: 0,
            };
            let mut t = TableState::new(grid, window, cx);
            t.col_selectable = false;
            t.loop_selection = false;
            t
        });
        let subs = vec![
            cx.observe(&pages, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &pages,
                window,
                |this, _, ev: &SqlEvent, window, cx| match ev {
                    // Studio hands it on.
                    SqlEvent::Ask(_) => {}
                    SqlEvent::Migrations => this.go(Place::Migrations, cx),
                    SqlEvent::Explore(table) => {
                        this.before.clear();
                        this.open(table, View::default(), window, cx);
                    }
                    SqlEvent::Query(table, sql) => this.query(table, sql.clone(), window, cx),
                },
            ),
            cx.observe_in(&database, window, |this, _, window, cx| {
                this.follow_database(window, cx)
            }),
            cx.observe_in(&workspace, window, |this, _, window, cx| {
                // The fixtures may have changed with the sources.
                if this.fixtures.take().is_some() && this.on_fixtures {
                    this.source_is(true, window, cx);
                }
            }),
            cx.subscribe(&tables_like, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe_in(&find, window, |this, find, ev, window, cx| {
                let text = find.read(cx).value().to_string();
                if matches!(ev, InputEvent::Change) && this.view.find != text {
                    this.view.find = text;
                    this.load(window, cx);
                }
            }),
            cx.subscribe_in(&editor, window, |this, _, ev, _, cx| {
                if let InputEvent::PressEnter {
                    secondary: true, ..
                } = ev
                {
                    this.run(false, cx);
                }
            }),
            cx.subscribe(&grid, |this, _, ev: &TableEvent, cx| match ev {
                TableEvent::SelectRow(row) => this.look_at(*row, cx),
                TableEvent::ClearSelection => {
                    this.record = None;
                    cx.notify();
                }
                _ => {}
            }),
        ];
        let mut v = Self {
            workspace,
            database,
            pages,
            place: Place::Rows,
            alone: false,
            fixtures: None,
            on_fixtures: false,
            tables: Arc::default(),
            ours: HashSet::new(),
            built_in: false,
            at: None,
            view: View::default(),
            custom: false,
            before: Vec::new(),
            editor,
            given: String::new(),
            names,
            tables_like,
            find,
            grid,
            record: None,
            error: None,
            note: "".into(),
            turn: 0,
            seen: None,
            _load: None,
            _look: None,
            _around: None,
            _subs: subs,
        };
        v.follow_database(window, cx);
        v
    }

    fn conn(&self, cx: &App) -> Option<Shared> {
        match self.on_fixtures {
            true => self.fixtures.clone(),
            false => self.database.read(cx).conn(),
        }
    }

    fn dialect(&self, cx: &App) -> Dialect {
        match self.on_fixtures {
            true => Dialect::Sqlite,
            false => self.database.read(cx).dialect().unwrap_or(Dialect::Sqlite),
        }
    }

    fn table(&self) -> Option<&Table> {
        let at = self.at.as_ref()?;
        self.tables.iter().find(|t| t.name == *at)
    }

    /// The database is another one, or has other rows or tables.
    fn follow_database(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let db = self.database.read(cx);
        let now = db
            .conn()
            .map(|c| (Arc::as_ptr(&c) as *const () as usize, db.version()));
        if !self.on_fixtures && self.seen != now {
            self.seen = now;
            self.look(window, cx);
        }
        cx.notify();
    }

    /// Look at the test fixtures, or at the database.
    fn source_is(&mut self, fixtures: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.on_fixtures = fixtures;
        self.before.clear();
        self.view = View::default();
        self.custom = false;
        if fixtures && self.fixtures.is_none() {
            let ws = self.workspace.read(cx);
            let made = match &ws.project {
                Some(p) => explore::fixtures(&ws.dir, p).map_err(|e| format!("{e:#}")),
                None => Err("the project could not be read".into()),
            };
            match made {
                Ok(c) => self.fixtures = Some(Arc::new(Mutex::new(c))),
                Err(e) => {
                    self.tables = Arc::default();
                    self.error = Some(e.into());
                    cx.notify();
                    return;
                }
            }
        }
        self.look(window, cx);
    }

    /// Read the tables, then the rows in view.
    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(conn) = self.conn(cx) else {
            self.tables = Arc::default();
            self.at = None;
            self.record = None;
            cx.notify();
            return;
        };
        let job = cx.background_spawn(async move {
            let mut c = conn.lock().map_err(|_| "the connection broke")?;
            explore::tables(&mut c).map_err(|e| format!("{e:#}"))
        });
        self._look = Some(cx.spawn_in(window, async move |this, cx| {
            let read = job.await;
            let _ = this.update_in(cx, |v, window, cx| {
                match read {
                    Ok(t) => v.tables = Arc::new(t),
                    Err(e) => v.error = Some(e.into()),
                }
                let project = v.workspace.read(cx).project.as_ref();
                if let Some(s) = project.and_then(|p| p.schema.as_ref()) {
                    v.ours = ours(s, &v.tables);
                }
                *v.names.borrow_mut() = {
                    let columns = v.tables.iter().flat_map(|t| &t.columns);
                    let all: std::collections::BTreeSet<String> = (v.tables.iter())
                        .map(|t| t.name.clone())
                        .chain(columns.map(|c| c.name.clone()))
                        .collect();
                    all.into_iter().collect()
                };
                // A query of one's own stays; its result is not run again.
                if v.custom {
                    cx.notify();
                } else if v.table().is_some() {
                    v.load(window, cx);
                } else if let Some(first) = v.first(cx) {
                    v.open(&first, View::default(), window, cx);
                } else {
                    cx.notify();
                }
            });
        }));
    }

    /// The table to begin with: of what the app is about, the one with the
    /// most rows.
    fn first(&self, cx: &App) -> Option<String> {
        let schema = self.workspace.read(cx).project.as_ref()?.schema.as_ref();
        let about = |t: &&Table| {
            let mut models = schema.into_iter().flat_map(|s| s.models.values());
            models.any(|m| {
                m.table == t.name && m.origin == Origin::Project && m.scope != Scope::TenantRoot
            })
        };
        let own = self.tables.iter().filter(about);
        own.max_by_key(|t| t.rows)
            .or(self.tables.first())
            .map(|t| t.name.clone())
    }

    fn open(&mut self, table: &str, view: View, window: &mut Window, cx: &mut Context<Self>) {
        self.place = Place::Rows;
        self.custom = false;
        self.at = Some(table.into());
        let find = view.find.clone();
        self.view = view;
        self.find.update(cx, |f, cx| f.set_value(find, window, cx));
        self.load(window, cx);
    }

    /// The rows of `table` whose `column` is `id`, with a way back.
    fn follow(
        &mut self,
        table: &str,
        column: &str,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(at) = &self.at {
            self.before.push((at.clone(), self.view.clone()));
        }
        let view = View {
            only: vec![(column.into(), Some(id))],
            ..View::default()
        };
        self.open(table, view, window, cx);
    }

    fn only(
        &mut self,
        column: String,
        value: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.view.only.retain(|o| o.0 != column);
        self.view.only.push((column, value));
        self.custom = false;
        self.load(window, cx);
    }

    /// Show the rows of the view from the first.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let d = self.dialect(cx);
        if let Some(sql) = self.table().map(|t| t.select(&self.view, d)) {
            self.custom = false;
            self.given = sql;
            let given = self.given.clone();
            self.editor
                .update(cx, |e, cx| e.set_value(given, window, cx));
        }
        self.fetch(false, false, cx);
    }

    /// Run a query with `table` in view, to read, edit and run again.
    fn query(&mut self, table: &str, sql: String, window: &mut Window, cx: &mut Context<Self>) {
        self.place = Place::Rows;
        self.at = Some(table.into());
        self.view = View::default();
        self.editor.update(cx, |e, cx| e.set_value(sql, window, cx));
        self.run(false, cx);
    }

    /// Run what the editor holds; it changes the database only when `allow`ed.
    fn run(&mut self, allow: bool, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).value().to_string();
        if text != self.given {
            self.custom = true;
            self.given = text;
        }
        self.fetch(false, allow, cx);
    }

    /// The rows of the query in view, or those after the ones it has.
    fn fetch(&mut self, more: bool, allow: bool, cx: &mut Context<Self>) {
        let Some(conn) = self.conn(cx) else {
            return;
        };
        let table = self.table().filter(|_| !self.custom).cloned();
        let (sql, all) = (self.given.clone(), self.tables.clone());
        self.turn += 1;
        let turn = self.turn;
        let skip = self.grid.update(cx, |g, _| {
            let g = g.delegate_mut();
            g.loading = true;
            if more {
                g.page.rows.len()
            } else {
                0
            }
        });
        if !more {
            self.record = None;
            self.note = "".into();
        }
        let of = table.clone();
        let job = cx.background_spawn(async move {
            let mut c = conn.lock().map_err(|_| "the connection broke")?;
            let page = match &of {
                Some(_) => explore::read(&mut c, &sql, skip, PAGE),
                None => explore::run(&mut c, &sql, allow, MOST),
            }
            .map_err(|e| format!("{e:#}"))?;
            let names = explore::named(&mut c, &all, of.as_ref(), &page).unwrap_or_default();
            Ok::<_, String>((page, names))
        });
        self._load = Some(cx.spawn(async move |this, cx| {
            let read = job.await;
            let _ = this.update(cx, |v, cx| {
                if v.turn == turn {
                    v.show(table, read, more, cx);
                }
            });
        }));
        cx.notify();
    }

    fn show(
        &mut self,
        table: Option<Table>,
        read: Result<(Page, HashMap<String, Named>), String>,
        more: bool,
        cx: &mut Context<Self>,
    ) {
        let changed = read.as_ref().ok().and_then(|r| r.0.changed);
        let view = self.view.clone();
        self.error = read.as_ref().err().map(|e| e.clone().into());
        self.grid.update(cx, |t, cx| {
            let g = t.delegate_mut();
            g.loading = false;
            match read {
                Ok((page, names)) if more => {
                    let page = arranged(page, table.as_ref());
                    g.page.rows.extend(page.rows);
                    g.page.more = page.more;
                    g.names.extend(names);
                }
                Ok((page, names)) => {
                    g.page = arranged(page, table.as_ref());
                    g.names.extend(names);
                    g.table = table;
                    g.lay_out(&view);
                    t.clear_selection(cx);
                    if !t.delegate().page.rows.is_empty() {
                        t.scroll_to_row(0, cx);
                    }
                }
                // What could not be read is not what is shown.
                Err(_) => {
                    g.page = Page::default();
                    g.columns.clear();
                }
            }
            t.refresh(cx);
            // The one record asked for is the one to look at.
            if !more && t.delegate().page.rows.len() == 1 {
                t.set_selected_row(0, cx);
            }
            cx.notify();
        });
        if let Some(n) = changed {
            self.note = format!("{} rows changed", grouped(n as i64)).into();
            self.database.update(cx, |d, cx| d.reread(cx));
        }
        cx.notify();
    }

    /// Show a record by itself, and count the ones that name it.
    fn look_at(&mut self, row: usize, cx: &mut Context<Self>) {
        self.record = Some(Record { row, around: None });
        let id = self.grid.read(cx).delegate().id(row).cloned();
        let table = self.table().filter(|_| !self.custom).cloned();
        if let (Some(conn), Some(t), Some(id)) = (self.conn(cx), table, id) {
            let all = self.tables.clone();
            let job = cx.background_spawn(async move {
                let mut c = conn.lock().map_err(|_| "the connection broke")?;
                explore::around(&mut c, &all, &t, &id).map_err(|e| format!("{e:#}"))
            });
            self._around = Some(cx.spawn(async move |this, cx| {
                let found = job.await;
                let _ = this.update(cx, |v, cx| {
                    if let Some(r) = &mut v.record {
                        r.around = Some(found);
                    }
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((table, view)) = self.before.pop() {
            self.open(&table, view, window, cx);
        }
    }

    /// The model behind the table in view, when it can get rows from seeds.
    fn seeded(&self, cx: &App) -> Option<String> {
        let schema = self.workspace.read(cx).project.as_ref()?.schema.as_ref()?;
        let own = !self.on_fixtures && self.database.read(cx).own();
        let m = more::model(schema, self.at.as_ref()?)?;
        own.then(|| m.name.clone())
    }

    pub fn go(&mut self, place: Place, cx: &mut Context<Self>) {
        self.place = place;
        cx.notify();
    }

    /// Which database is in view, and what else could be.
    fn source(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.weak_entity();
        let db = self.database.read(cx);
        let (own, open) = (db.own(), db.conn().is_some());
        let label = match (self.on_fixtures, own || !open) {
            (true, _) => "Test fixtures".to_string(),
            // Where it is; its name is in the tip.
            (_, true) => (db.named(cx).split(',').next().unwrap_or_default()).to_string(),
            _ => db.described().unwrap_or_default(),
        };
        let fixtures = self.on_fixtures;
        Button::new("source")
            .small()
            .ghost()
            .label(label)
            .dropdown_caret(true)
            .tooltip(format!("The database in view: {}", db.named(cx)))
            .dropdown_menu(move |menu, _, _| {
                let item = |label: &'static str, on: bool, act: Act| {
                    let me = me.clone();
                    PopupMenuItem::new(label)
                        .checked(on)
                        .on_click(move |_, window, cx| {
                            let _ = me.update(cx, |v, cx| act(v, window, cx));
                        })
                };
                menu.item(item(
                    "Project database",
                    !fixtures && own,
                    |v, window, cx| {
                        if !v.database.read(cx).own() {
                            v.database.update(cx, |d, cx| d.find(cx));
                        }
                        v.source_is(false, window, cx);
                    },
                ))
                .item(item("Test fixtures", fixtures, |v, window, cx| {
                    v.source_is(true, window, cx)
                }))
                .separator()
                .item(item("Read again", false, |v, window, cx| {
                    v.look(window, cx)
                }))
                .item(item("Database settings…", false, |_, _, cx| {
                    cx.emit(ExplorerEvent::Settings)
                }))
            })
    }

    /// The pages, what waits on each, and the database in view.
    fn bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let waits = self.pages.read(cx).waits(cx);
        let new = self.database.read(cx).unseeded().len();
        let page = |id: &'static str, waits: Option<String>, on: bool| {
            let label = match &waits {
                Some(w) => format!("{id} · {w}"),
                None => id.to_string(),
            };
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .map(|d| match (on, waits.is_some()) {
                    (true, _) => d.bg(theme.accent).text_color(theme.link),
                    (_, true) => d.text_color(theme.warning),
                    _ => d,
                })
                .when(!on, |d| d.hover(|s| s.bg(theme.muted)))
                .child(label)
        };
        let tables = !matches!(self.place, Place::Migrations | Place::Seeds);
        div()
            .flex()
            .items_center()
            .gap_1()
            .px_3()
            .py_1p5()
            .bg(theme.sidebar)
            .border_b_1()
            .border_color(theme.border)
            .child(
                page("Tables", None, tables)
                    .on_click(cx.listener(|this, _, _, cx| this.go(Place::Rows, cx))),
            )
            .child(
                page("Migrations", waits, self.place == Place::Migrations).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.pages.update(cx, |p, cx| p.pick(None, cx));
                        this.go(Place::Migrations, cx)
                    },
                )),
            )
            .child(
                page(
                    "Seeds",
                    (new > 0).then(|| format!("{new} to load")),
                    self.place == Place::Seeds,
                )
                .on_click(cx.listener(|this, _, _, cx| this.go(Place::Seeds, cx))),
            )
            .child(div().flex_1())
            .child(self.source(cx))
    }

    fn list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let like = self.tables_like.read(cx).value().trim().to_lowercase();
        let (own, rest): (Vec<&Table>, Vec<&Table>) = (self.tables.iter())
            .filter(|t| t.name.contains(&like))
            .partition(|t| self.ours.contains(&t.name));
        let item = |id: String, on: bool| {
            div()
                .id(SharedString::from(id))
                .flex()
                .items_center()
                .gap_2()
                .px_2p5()
                .py_1p5()
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .map(|d| match on {
                    true => d.bg(theme.accent).text_color(theme.link),
                    false => d.hover(|s| s.bg(theme.muted)),
                })
        };
        let muted = theme.muted_foreground;
        let in_tables = !matches!(self.place, Place::Advice);
        let row = |t: &Table, cx: &mut Context<Self>| {
            let name = t.name.clone();
            let on = in_tables && self.at.as_ref() == Some(&t.name);
            item(format!("table-{name}"), on)
                .child(
                    div()
                        .text_xs()
                        .when(!on, |d| d.text_color(muted))
                        .child("▦"),
                )
                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(t.rows.map_or("?".into(), grouped)),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.before.clear();
                    this.open(&name, View::default(), window, cx);
                }))
                .into_any_element()
        };
        let (many, count) = (own.len(), rest.len());
        let own: Vec<AnyElement> = own.into_iter().map(|t| row(t, cx)).collect();
        // What is looked for is not hidden.
        let open = self.built_in || !like.is_empty();
        let rest: Vec<AnyElement> = match open {
            true => rest.into_iter().map(|t| row(t, cx)).collect(),
            false => Vec::new(),
        };
        let tips = self.pages.read(cx).tips(None);
        let line = || div().my_3().h(px(1.)).bg(theme.border);
        let label = |text: String| ui::label(text, cx).px_2p5().py_1p5();
        let advice = item("advice".into(), self.place == Place::Advice)
            .child(div().text_xs().text_color(theme.warning).child("◇"))
            .child(div().flex_1().child("Index advice"))
            .when(tips > 0, |d| {
                d.child(div().text_xs().text_color(muted).child(tips.to_string()))
            });
        let filters = item("filters".into(), false)
            .child(div().text_xs().text_color(muted).child("⌘"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child("Row filters and list queries"),
            );
        div()
            .w(px(250.))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .p_3()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(Input::new(&self.tables_like).cleanable(true))
            .child(
                div()
                    .id("tables")
                    .flex_1()
                    .min_h_0()
                    .mt_3()
                    .overflow_y_scroll()
                    .child(label(format!("Tables · {many}")))
                    .children(own)
                    .when(count > 0, |d| {
                        let mark = if open { "▾" } else { "▸" };
                        d.child(line()).child(
                            label(format!("{mark}  Built in · {count}"))
                                .id("built-in")
                                .cursor_pointer()
                                .tooltip(ui::tip("Tables that come with the runtime: other kinds of callers, credentials, grants, the audit log"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.built_in = !this.built_in;
                                    cx.notify();
                                })),
                        )
                    })
                    .children(rest)
                    .child(line())
                    .child(label("Review".into()))
                    .child(advice.on_click(cx.listener(|this, _, _, cx| {
                        this.go(Place::Advice, cx)
                    })))
                    .child(filters.on_click(cx.listener(|this, _, window, cx| {
                        if let Some(t) = this.at.clone() {
                            SqlView::open_filters(this.pages.clone(), t, window, cx);
                        }
                    }))),
            )
    }

    /// The table's name, what waits for it, and its tabs.
    fn header(&self, t: &Table, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let waits = self.pages.read(cx).waits(cx);
        let tips = self.pages.read(cx).tips(Some(&t.name));
        let rows = t.rows.map(|n| match n {
            1 => "· 1 row".to_string(),
            n => format!("· {} rows", grouped(n)),
        });
        let above = match self.before.last() {
            Some((from, _)) => ui::link("back", format!("← {from}"), cx)
                .on_click(cx.listener(|this, _, window, cx| this.back(window, cx)))
                .into_any_element(),
            None => div().child("Tables").into_any_element(),
        };
        let add = self
            .seeded(cx)
            .map(|model| self.add(model, cx).into_any_element());
        let tab = |label: &'static str, place: Place, tip: Option<String>| {
            let on = self.place == place;
            div()
                .id(label)
                .flex()
                .gap_1()
                .px_1()
                .pb_2p5()
                .mb(px(-1.))
                .border_b_2()
                .border_color(match on {
                    true => theme.link,
                    false => gpui_kit::transparent_black(),
                })
                .cursor_pointer()
                .text_color(if on { theme.link } else { muted })
                .when(!on, |d| d.hover(|s| s.text_color(theme.foreground)))
                .child(label)
                .children(tip.map(|t| div().text_color(theme.warning).child(t)))
                .on_click(cx.listener(move |this, _, _, cx| this.go(place.clone(), cx)))
        };
        let tips = (tips > 0).then(|| match tips {
            1 => "· 1 tip".to_string(),
            n => format!("· {n} tips"),
        });
        div()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(theme.border)
            .px_5()
            .pt_4()
            .child(div().text_xs().text_color(muted).child(above))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_end()
                            .gap_2()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(25.))
                                    .font_weight(FontWeight::BOLD)
                                    .child(t.name.clone()),
                            )
                            .children(
                                rows.map(|r| div().pb_1().text_sm().text_color(muted).child(r)),
                            ),
                    )
                    .children(waits.filter(|_| !self.on_fixtures).map(|w| {
                        div()
                            .id("waits")
                            .text_sm()
                            .text_color(theme.warning)
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .child(match w.strip_suffix(" to apply") {
                                Some("1") => "1 migration to apply →".to_string(),
                                Some(n) => format!("{n} migrations to apply →"),
                                None => format!("{w} →"),
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pages.update(cx, |p, cx| p.pick(None, cx));
                                this.go(Place::Migrations, cx)
                            }))
                    }))
                    .children(add),
            )
            .child(
                div()
                    .mt_4()
                    .flex()
                    .gap_5()
                    .child(tab("Rows", Place::Rows, None))
                    .child(tab("Columns", Place::Columns, None))
                    .child(tab("Indexes", Place::Indexes, tips))
                    .child(tab("History", Place::History, None)),
            )
    }

    /// More rows for the table in view.
    fn add(&self, model: String, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.weak_entity();
        let table = self.at.clone().unwrap_or_default();
        let db = self.database.read(cx);
        let wait = db.busy() || db.stuck() || db.pending().is_some_and(|p| !p.is_empty());
        Button::new("add-rows")
            .small()
            .outline()
            .label("Add rows")
            .dropdown_caret(true)
            .disabled(wait)
            .tooltip("Make up rows that fit the model. They are kept as a seed file, so a new database has them too")
            .dropdown_menu(move |mut menu, _, _| {
                for n in [10usize, 100, 1000] {
                    let (me, table) = (me.clone(), table.clone());
                    menu = menu.item(PopupMenuItem::new(format!("{n} more")).on_click(
                        move |_, _, cx| {
                            let _ = me.update(cx, |v, cx| {
                                v.database.update(cx, |d, cx| d.add_rows(&table, n, cx));
                            });
                        },
                    ));
                }
                let (me, model) = (me.clone(), model.clone());
                menu.separator().item(PopupMenuItem::new("Describe them to the agent…").on_click(
                    move |_, _, cx| {
                        let task = format!("Add seed data for {model}: a new numbered file in seeds/, with [fixtures] for records that matter one by one and [[generate]] for many. Ask me first what the records should be like. Check it with the seeds tool, and change nothing else.");
                        let _ = me.update(cx, |_, cx| cx.emit(ExplorerEvent::Ask(task)));
                    },
                ))
            })
    }

    /// The query behind the rows, and what came of it.
    fn rows(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let lines = self
            .editor
            .read(cx)
            .value()
            .split('\n')
            .count()
            .clamp(1, 10);
        let changed = self.custom || self.view != View::default();
        // A line or two need no numbers, which the editor cannot leave out.
        let bare = GutterStyle::default()
            .with_gap(px(0.))
            .with_line_number_font_size(px(1.))
            .with_line_number_color(gpui_kit::transparent_black())
            .with_active_line_number_color(gpui_kit::transparent_black());
        let editor = div()
            .flex()
            .flex_col()
            .gap_2()
            .px_4()
            .py_3()
            .child(
                // The gutter is out of sight at the left.
                div()
                    .h(px(lines as f32 * 20. + 18.))
                    .overflow_hidden()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.muted)
                    .child(
                        div().h_full().ml(px(-16.)).child(
                            Editor::new(&self.editor)
                                .gutter_style(bare)
                                .appearance(false)
                                .h_full(),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        Button::new("run-sql")
                            .small()
                            .primary()
                            .label("▶ Run query")
                            .on_click(cx.listener(|this, _, _, cx| this.run(false, cx))),
                    )
                    .child(div().text_xs().text_color(muted).child("Ctrl + Enter"))
                    .child(div().flex_1())
                    .when(changed, |d| {
                        d.child(
                            Button::new("reset-sql")
                                .small()
                                .ghost()
                                .label("Reset SQL")
                                .tooltip("Back to every row of the table")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if let Some(t) = this.at.clone() {
                                        this.open(&t, View::default(), window, cx);
                                    }
                                })),
                        )
                    })
                    .child(
                        div()
                            .w(px(180.))
                            .child(Input::new(&self.find).small().cleanable(true)),
                    ),
            );
        let own = !self.on_fixtures && self.database.read(cx).own();
        let result = match &self.error {
            Some(e) => {
                let changes = own && e.as_ref() == explore::READS;
                div()
                    .px_5()
                    .py_3()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_3()
                    .text_sm()
                    .child(div().text_color(theme.danger).child(e.clone()))
                    .when(changes, |d| {
                        d.child(
                            Button::new("change")
                                .small()
                                .danger()
                                .label("Run it and change the database")
                                .on_click(cx.listener(|this, _, _, cx| this.run(true, cx))),
                        )
                    })
                    .into_any_element()
            }
            None => DataTable::new(&self.grid)
                .stripe(false)
                .bordered(false)
                .large()
                .into_any_element(),
        };
        let grid = self.grid.read(cx).delegate();
        let (n, more) = (grid.page.rows.len(), grid.page.more);
        let count = match (more, n) {
            (true, n) => format!("The first {} rows", grouped(n as i64)),
            (_, 1) => "1 row".into(),
            (_, n) => format!("{} rows", grouped(n as i64)),
        };
        // A whole table has its count in the title.
        let count =
            (changed && self.error.is_none() && !grid.loading && grid.page.changed.is_none())
                .then_some(count);
        let said = match self.on_fixtures {
            true => None,
            false => self.database.read(cx).message().map(|m| m.to_string()),
        };
        let note = Some(self.note.to_string()).filter(|n| !n.is_empty());
        let foot: Vec<String> = [count, note.or(said)].into_iter().flatten().collect();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(editor)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(result),
            )
            .when(!foot.is_empty(), |d| {
                d.child(
                    div()
                        .px_5()
                        .py_1p5()
                        .border_t_1()
                        .border_color(theme.border)
                        .text_xs()
                        .text_color(muted)
                        .child(foot.join(" · ")),
                )
            })
            .into_any_element()
    }

    fn structure(&self, t: &Table, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let columns: Vec<Div> = (t.columns.iter().enumerate())
            .map(|(i, c)| {
                let to = c.to.clone().map(|to| {
                    ui::link(("goes", i), format!("→ {to}"), cx).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.open(&to, View::default(), window, cx);
                            this.go(Place::Columns, cx);
                        },
                    ))
                });
                let default = c.default.as_ref().map(|d| {
                    // `'open'::text` is `open` to a person.
                    let d = d.split("::").next().unwrap_or(d);
                    format!("default {}", d.trim_matches('\''))
                });
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.muted)
                    .text_sm()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(c.name.clone()),
                    )
                    .children(to)
                    .children(default.map(|d| {
                        div()
                            .max_w(px(220.))
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(d)
                    }))
                    .child(
                        div()
                            .font_family(mono.clone())
                            .text_xs()
                            .text_color(theme.link)
                            .child(kind(&c.ty)),
                    )
                    .children(
                        (c.name == "id")
                            .then(|| ui::badge("Primary key"))
                            .or((!c.nullable).then(|| ui::badge("Required"))),
                    )
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .children(columns)
            .when(!t.checks.is_empty(), |d| {
                d.child(ui::label("Checks", cx).mt_3())
                    .children(t.checks.iter().map(|c| {
                        div()
                            .text_xs()
                            .font_family(mono.clone())
                            .text_color(muted)
                            .child(c.clone())
                    }))
            })
            .into_any_element()
    }

    /// What goes with the agent: things to ask about the table in view,
    /// while no agent runs, and the record picked in the grid.
    pub fn aside(&self, idle: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mut out = div().flex().flex_col().gap_2().p_3();
        let tables = !matches!(self.place, Place::Migrations | Place::Seeds | Place::Advice);
        let at = self.at.clone().filter(|_| tables);
        if let (true, Some(t)) = (idle, &at) {
            let ask = [
                ("Who can see these rows?", format!("Who may read, create, change and delete records of the table {t}, by role and by relation to the record? Read the policies and answer in a few lines. Change nothing.")),
                ("Which indexes would help?", format!("Which indexes would help the queries on the table {t}? Use the advise and list tools, say what each would serve and cost, and change nothing until I choose.")),
                ("Add rows that test the rules", format!("Add seed data around the table {t} that exercises its access rules: records that some callers may see and others may not, in more than one tenant. Write a new numbered file in seeds/, check it with the seeds tool, then tell me who should see what.")),
                ("Describe this table", format!("What is the table {t} for, how does it relate to the others, and which rules hold for its fields? Answer in a few lines. Change nothing.")),
            ];
            out =
                out.child(ui::label("Suggested questions", cx).py_1())
                    .children(ask.into_iter().map(|(q, task)| {
                        let theme = cx.theme();
                        div()
                            .id(q)
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.muted)
                            .text_sm()
                            .cursor_pointer()
                            .hover(|s| s.border_color(theme.primary))
                            .child(format!("{q} ↗"))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ExplorerEvent::Ask(task.clone()))
                            }))
                    }));
        }
        let card = self.card(cx);
        let any = card.is_some() || (idle && at.is_some());
        any.then(|| out.children(card).into_any_element())
    }

    /// The record picked in the grid: its fields, and what names it.
    fn card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let r = (self.record.as_ref()).filter(|_| self.place == Place::Rows)?;
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let grid = self.grid.read(cx).delegate();
        let id = grid.id(r.row).cloned();
        let title = match (&id, grid.table.is_some()) {
            (Some(id), true) => format!("Record {}", explore::short(id)),
            _ => format!("Result row {}", r.row + 1),
        };
        let line = |name: String, value: AnyElement| {
            div()
                .flex()
                .gap_3()
                .text_sm()
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(relative(0.5))
                        .truncate()
                        .text_color(muted)
                        .child(name),
                )
                .child(div().flex_1().min_w_0().flex().justify_end().child(value))
        };
        let mut lines: Vec<Div> = Vec::new();
        for (i, (name, value)) in (grid.page.columns.iter())
            .zip(grid.page.rows.get(r.row)?)
            .enumerate()
        {
            let shown = match (grid.named(r.row, i), value) {
                (Some((id, n)), _) => {
                    let (table, id) = (n.table.clone(), id.clone());
                    let text = n.label.clone().unwrap_or_else(|| explore::short(&id));
                    ui::link(("field", i), format!("{text} ↗"), cx)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.follow(&table, "id", id.clone(), window, cx)
                        }))
                        .into_any_element()
                }
                (None, Some(v)) => div().min_w_0().child(explore::short(v)).into_any_element(),
                // What is not set says nothing.
                (None, None) => continue,
            };
            lines.push(line(name.clone(), shown));
        }
        let around = match (&r.around, &id) {
            (Some(Ok(found)), Some(id)) => found
                .iter()
                .enumerate()
                .map(|(i, (table, column, n))| {
                    let (t, c, id) = (table.clone(), column.clone(), id.clone());
                    let to = ui::link(("around", i), format!("{} ↗", grouped(*n)), cx).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.follow(&t, &c, id.clone(), window, cx)
                        }),
                    );
                    line(table.clone(), to.into_any_element())
                })
                .collect(),
            _ => Vec::new(),
        };
        Some(
            ui::card(cx)
                .mt_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::BOLD)
                                .child(title),
                        )
                        .child(
                            Button::new("close-record")
                                .xsmall()
                                .ghost()
                                .icon(IconName::Close)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.record = None;
                                    this.grid.update(cx, |g, cx| g.clear_selection(cx));
                                    cx.notify();
                                })),
                        ),
                )
                .children(lines)
                .when(!around.is_empty(), |d| {
                    d.child(ui::label("Referenced by", cx).mt_2())
                        .children(around)
                })
                .into_any_element(),
        )
    }

    /// With no database there, what to do about it.
    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let db = self.database.read(cx);
        let busy = db.busy();
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("This project has no database yet"),
            )
            .child(
                div()
                    .max_w(px(420.))
                    .text_center()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(db.message().unwrap_or_else(|| {
                        format!(
                            "Studio makes {}, with the migrations and seeds of the project.",
                            db.named(cx)
                        )
                        .into()
                    })),
            )
            .child(
                Button::new("make-database")
                    .primary()
                    .label("Make the database")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.database.update(cx, |d, cx| d.start(cx));
                    })),
            )
            .into_any_element()
    }

    /// A page of its own, with the way back to the table.
    fn page(&self, title: &'static str, body: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id(title)
            .size_full()
            .overflow_y_scroll()
            .p_5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .mb_4()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(25.))
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    )
                    .children(self.at.clone().map(|t| {
                        Button::new("to-table")
                            .small()
                            .outline()
                            .label(format!("← Back to {t}"))
                            .on_click(cx.listener(|this, _, _, cx| this.go(Place::Rows, cx)))
                    })),
            )
            .child(body)
            .into_any_element()
    }

    /// What is in the middle.
    fn main(&self, cx: &mut Context<Self>) -> AnyElement {
        let pages = self.pages.clone();
        match self.place {
            Place::Migrations => {
                let body = pages.update(cx, |p, cx| p.migrations(cx));
                return self.page("Migrations", body, cx);
            }
            Place::Seeds => {
                let body = pages.update(cx, |p, cx| p.seeds(cx));
                return self.page("Seeds", body, cx);
            }
            Place::Advice => {
                let body = pages.update(cx, |p, cx| p.advice(cx));
                return self.page("Index advice", body, cx);
            }
            _ => {}
        }
        if self.conn(cx).is_none() && !self.on_fixtures {
            return self.nothing(cx);
        }
        let Some(t) = self.table().cloned() else {
            let theme = cx.theme();
            return div()
                .p_5()
                .text_color(theme.muted_foreground)
                .child(self.error.clone().unwrap_or("No tables yet.".into()))
                .into_any_element();
        };
        let body = match self.place {
            Place::Rows => self.rows(cx),
            _ => {
                let body = match self.place {
                    Place::Columns => self.structure(&t, cx),
                    Place::Indexes => pages.update(cx, |p, cx| p.indexes(&t.name, cx)),
                    _ => {
                        let changes = pages.update(cx, |p, cx| p.timeline(Some(&t.name), cx));
                        div().flex().flex_col().children(changes).into_any_element()
                    }
                };
                div()
                    .id("tab")
                    .size_full()
                    .overflow_y_scroll()
                    .p_5()
                    .child(body)
                    .into_any_element()
            }
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.header(&t, cx))
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}

/// A type in as few words as it takes.
fn kind(ty: &str) -> String {
    let ty = ty.strip_suffix(" with time zone").unwrap_or(ty);
    ty.replace("character varying", "varchar")
}

impl Render for ExplorerView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let alone = self.alone;
        let record = alone.then(|| self.aside(false, cx)).flatten();
        let border = cx.theme().border;
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.bar(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.list(cx))
                    .child(div().flex_1().min_w_0().h_full().child(self.main(cx)))
                    .children(record.map(|r| {
                        div()
                            .id("beside")
                            .w(px(290.))
                            .flex_shrink_0()
                            .h_full()
                            .overflow_y_scroll()
                            .border_l_1()
                            .border_color(border)
                            .child(r)
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{explore, grouped, ours, Dialect};
    use proton_core::schema::{compile_for, Runtime, Source};

    #[test]
    fn counts_are_grouped() {
        let all = [0, 999, 1000, 3001, 1234567].map(grouped);
        assert_eq!(all, ["0", "999", "1,000", "3,001", "1,234,567"]);
    }

    #[test]
    fn the_tables_of_the_app_come_first() {
        let source = Source {
            name: "app.cedarschema".into(),
            text: "@tenant entity Shop { admin: Role };
                   entity Tag in [Shop] { shop: Shop, name: String };
                   entity Order in [Shop] { shop: Shop, customer: Human, tags: Set<Tag> };"
                .into(),
        };
        let schema = compile_for(&[source], Runtime::Atom).schema.unwrap();
        let mut c = proton_cli::db::memory().unwrap();
        c.batch(&proton_core::sql::ddl(&schema, Dialect::Sqlite))
            .unwrap();
        let tables = explore::tables(&mut c).unwrap();
        let ours = ours(&schema, &tables);
        for t in ["tenants", "tag", "order", "order_tags", "human"] {
            assert!(ours.contains(t), "{t} in {ours:?}");
        }
        assert!(tables.len() > ours.len() && !ours.contains("device"));
    }
}

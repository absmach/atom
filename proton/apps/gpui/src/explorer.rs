//! The tables of the project's database, to look around in: their rows a page
//! at a time, the records around one, and the query behind each view. It
//! reads only, unless changes are allowed; more rows are a click away.

use crate::database::DatabaseView;
use crate::query::SqlCompletion;
use crate::ui;
use crate::workspace::Workspace;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Editor, EditorState, Input, InputEvent, InputState},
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
    /// Show the migrations and seeds.
    Setup,
}

impl EventEmitter<ExplorerEvent> for ExplorerView {}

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
    /// The test fixtures in place of the database, once asked for.
    fixtures: Option<Shared>,
    on_fixtures: bool,
    tables: Arc<Vec<Table>>,
    /// The tables that are the app's, not the runtime's.
    ours: HashSet<String>,
    built_in: bool,
    /// The table in view; none while a query of one's own is.
    at: Option<String>,
    view: View,
    columns: bool,
    /// The views before this one.
    before: Vec<(String, View)>,
    sql: Entity<EditorState>,
    show_sql: bool,
    /// The query of the view, as the editor was given it.
    given: String,
    names: Rc<std::cell::RefCell<Vec<String>>>,
    allow: bool,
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
                .chain([name.chars().count() + 3])
                .max()
                .unwrap_or(0);
            let c = Column::new(name.clone(), name.clone())
                .width(px((longest as f32 * 7.6 + 24.).clamp(70., 300.)))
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
        let cell = div()
            .id(("cell", row * 1000 + col))
            .size_full()
            .overflow_hidden()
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
                .child(text),
        }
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
        self.then(window, cx, |v, _, cx| v.fetch(true, cx));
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
        database: Entity<DatabaseView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let names = Rc::default();
        let sql = cx.new(|cx| {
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
            cx.observe_in(&database, window, |this, _, window, cx| {
                this.follow_database(window, cx)
            }),
            cx.observe_in(&workspace, window, |this, _, window, cx| {
                // The fixtures may have changed with the sources.
                if this.fixtures.take().is_some() && this.on_fixtures {
                    this.pick(true, window, cx);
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
            cx.subscribe_in(&sql, window, |this, _, ev, window, cx| {
                if let InputEvent::PressEnter {
                    secondary: true, ..
                } = ev
                {
                    this.run(window, cx);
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
            fixtures: None,
            on_fixtures: false,
            tables: Arc::default(),
            ours: HashSet::new(),
            built_in: false,
            at: None,
            view: View::default(),
            columns: false,
            before: Vec::new(),
            sql,
            show_sql: false,
            given: String::new(),
            names,
            allow: false,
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
    fn pick(&mut self, fixtures: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.on_fixtures = fixtures;
        self.allow = false;
        self.before.clear();
        self.view = View::default();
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
                if v.at.is_none() && !v.given.is_empty() {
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
        if self.at.as_deref() != Some(table) {
            self.columns = false;
        }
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
        self.load(window, cx);
    }

    /// Show the rows of the view from the first.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let d = self.dialect(cx);
        if let Some(t) = self.table() {
            self.given = t.select(&self.view, d);
            let given = self.given.clone();
            self.sql.update(cx, |e, cx| e.set_value(given, window, cx));
        }
        self.fetch(false, cx);
    }

    /// Put a query in the editor, to read, edit and run.
    pub fn set_query(&mut self, sql: String, window: &mut Window, cx: &mut Context<Self>) {
        self.show_sql = true;
        self.sql.update(cx, |e, cx| e.set_value(sql, window, cx));
        self.run(window, cx);
    }

    /// Run what the editor holds.
    fn run(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let text = self.sql.read(cx).value().to_string();
        if text != self.given {
            self.at = None;
            self.given = text;
        }
        self.fetch(false, cx);
    }

    /// The rows of the query in view, or those after the ones it has.
    fn fetch(&mut self, more: bool, cx: &mut Context<Self>) {
        let Some(conn) = self.conn(cx) else {
            return;
        };
        let table = self.table().cloned();
        let (sql, all, allow) = (self.given.clone(), self.tables.clone(), self.allow);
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
        if let (Some(conn), Some(t), Some(id)) = (self.conn(cx), self.table().cloned(), id) {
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

    fn list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let like = self.tables_like.read(cx).value().trim().to_lowercase();
        let (own, rest): (Vec<&Table>, Vec<&Table>) = (self.tables.iter())
            .filter(|t| t.name.contains(&like))
            .partition(|t| self.ours.contains(&t.name));
        let mut row = |t: &Table| {
            let name = t.name.clone();
            let on = self.at.as_ref() == Some(&t.name);
            div()
                .id(SharedString::from(format!("table-{name}")))
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .map(|d| match on {
                    true => d.bg(theme.primary.opacity(0.18)),
                    false => d.hover(|s| s.bg(theme.secondary)),
                })
                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(t.rows.map_or("?".into(), grouped)),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.before.clear();
                    this.open(&name, View::default(), window, cx);
                }))
                .into_any_element()
        };
        let own: Vec<AnyElement> = own.into_iter().map(&mut row).collect();
        // What is looked for is not hidden.
        let open = self.built_in || !like.is_empty();
        let count = rest.len();
        let rest: Vec<AnyElement> = match open {
            true => rest.into_iter().map(&mut row).collect(),
            false => Vec::new(),
        };
        let connected = self.database.read(cx).conn().is_some();
        let source = |id, label, tip, fixtures: bool| {
            Button::new(id)
                .small()
                .flex_1()
                .label(label)
                .tooltip(tip)
                .map(|b| ui::chosen(b, self.on_fixtures == fixtures, cx))
        };
        let database = source(
            "on-database",
            "Database",
            "The project's database, which the app runs on",
            false,
        );
        let fixtures = source(
            "on-fixtures",
            "Fixtures",
            "The records of access.tests.toml, in a database of their own",
            true,
        );
        div()
            .w(px(210.))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .border_r_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(database.on_click(cx.listener(|this, _, window, cx| {
                        this.pick(false, window, cx)
                    })))
                    .child(fixtures.on_click(cx.listener(|this, _, window, cx| {
                        this.pick(true, window, cx)
                    }))),
            )
            .when(connected && !self.on_fixtures, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(self.database.read(cx).named(cx)),
                )
            })
            .child(Input::new(&self.tables_like).small().cleanable(true))
            .child(
                div()
                    .id("tables")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(own)
                    .when(count > 0, |d| {
                        d.child(
                            div()
                                .id("built-in")
                                .mt_2()
                                .px_2()
                                .py_1()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .cursor_pointer()
                                .child(format!("{} Built in ({count})", if open { "▾" } else { "▸" }))
                                .tooltip(ui::tip("Tables that come with the runtime: other kinds of callers, credentials, grants, the audit log"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.built_in = !this.built_in;
                                    cx.notify();
                                })),
                        )
                    })
                    .children(rest),
            )
    }

    /// What waits for the database, with the button that does it.
    fn waiting(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let db = self.database.read(cx);
        if self.on_fixtures || db.conn().is_none() {
            return None;
        }
        let pending = db.pending().map_or(0, <[_]>::len);
        let seeds = db.unseeded();
        let (text, stuck) = match (db.stuck(), pending, seeds) {
            (true, ..) => (
                "The database cannot go on with these migrations.".to_string(),
                true,
            ),
            (_, 1.., _) => (format!("Migrations to apply: {pending}"), false),
            (_, _, 1..) => (format!("Seed files to load: {seeds}"), false),
            _ => return None,
        };
        let button = Button::new("go-on").small().primary().disabled(db.busy());
        let button = match (stuck, pending) {
            (true, _) => button.label("See why").on_click(cx.listener(|_, _, _, cx| {
                cx.emit(ExplorerEvent::Setup);
            })),
            (_, 1..) => button
                .label("Apply")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.database.update(cx, |d, cx| d.apply(cx));
                })),
            _ => button.label("Load").on_click(cx.listener(|this, _, _, cx| {
                this.database.update(cx, |d, cx| d.seed(cx));
            })),
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_1p5()
                .text_sm()
                .bg(theme.warning.opacity(0.12))
                .child(div().flex_1().min_w_0().child(text))
                .child(button)
                .into_any_element(),
        )
    }

    /// The value of a filter, as its record is called where it names one.
    fn chip(&self, value: &Option<String>, cx: &App) -> String {
        let Some(v) = value else {
            return "NULL".into();
        };
        let named = &self.grid.read(cx).delegate().names;
        let label = named.get(v).and_then(|n| n.label.clone());
        label.unwrap_or_else(|| explore::short(v))
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let grid = self.grid.read(cx).delegate();
        let (shown, more) = (grid.page.rows.len(), grid.page.more);
        let narrowed = !self.view.only.is_empty() || !self.view.find.trim().is_empty();
        let count = match self.table() {
            _ if self.error.is_some() => String::new(),
            Some(t) if !narrowed => t.rows.map_or(String::new(), |n| {
                format!("{} {}", grouped(n), if n == 1 { "row" } else { "rows" })
            }),
            _ if more => format!("the first {}", grouped(shown as i64)),
            _ => format!("{shown} {}", if shown == 1 { "row" } else { "rows" }),
        };
        let chips: Vec<AnyElement> = (self.view.only.iter().enumerate())
            .filter(|_| self.at.is_some())
            .map(|(i, (column, value))| {
                let text = format!("{column} = {} ✕", self.chip(value, cx));
                div()
                    .id(("only", i))
                    .px_2()
                    .rounded_full()
                    .text_xs()
                    .border_1()
                    .border_color(theme.primary)
                    .text_color(theme.link)
                    .cursor_pointer()
                    .child(text)
                    .tooltip(ui::tip("Show the other rows too"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.view.only.remove(i);
                        this.load(window, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let tab = |id, label, columns: bool| {
            Button::new(id)
                .small()
                .label(label)
                .map(|b| ui::chosen(b, self.columns == columns, cx))
        };
        let (rows, columns) = (
            tab("rows-tab", "Rows", false),
            tab("columns-tab", "Columns", true),
        );
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .when(!self.before.is_empty(), |d| {
                d.child(
                    Button::new("back")
                        .small()
                        .ghost()
                        .icon(IconName::ArrowLeft)
                        .tooltip("Back to the rows before")
                        .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                )
            })
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child(self.at.clone().unwrap_or_else(|| "Your query".into())),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(count),
            )
            .children(chips)
            .child(div().flex_1())
            .when(self.at.is_some(), |d| {
                d.child(rows.on_click(cx.listener(|this, _, _, cx| {
                    this.columns = false;
                    cx.notify();
                })))
                .child(columns.on_click(cx.listener(|this, _, _, cx| {
                    this.columns = true;
                    cx.notify();
                })))
            })
            .child(
                Button::new("sql")
                    .small()
                    .label("SQL")
                    .tooltip("The query behind these rows, to read or to change")
                    .map(|b| ui::chosen(b, self.show_sql, cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_sql = !this.show_sql;
                        cx.notify();
                    })),
            )
            .when(self.at.is_some() && !self.columns, |d| {
                d.child(
                    div()
                        .w(px(180.))
                        .child(Input::new(&self.find).small().cleanable(true)),
                )
            })
            .child(
                Button::new("reload")
                    .small()
                    .ghost()
                    .icon(IconName::Redo2)
                    .tooltip("Read the tables and rows again")
                    .on_click(cx.listener(|this, _, window, cx| this.look(window, cx))),
            )
            .children(self.seeded(cx).map(|model| self.add(model, cx)))
    }

    /// More rows for the table in view.
    fn add(&self, model: String, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.weak_entity();
        let table = self.at.clone().unwrap_or_default();
        let db = self.database.read(cx);
        let wait = db.busy() || db.stuck() || db.pending().is_some_and(|p| !p.is_empty());
        Button::new("add-rows")
            .small()
            .primary()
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

    fn editor(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let own = !self.on_fixtures && self.database.read(cx).own();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .border_b_1()
            .border_color(theme.border)
            .child(div().h(px(130.)).child(Editor::new(&self.sql).h_full()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("run-sql")
                            .small()
                            .primary()
                            .label("Run")
                            .tooltip("Run the query (Ctrl+Enter)")
                            .on_click(cx.listener(|this, _, window, cx| this.run(window, cx))),
                    )
                    .when(own, |d| {
                        d.child(
                            Button::new("allow")
                                .small()
                                .label("Allow changes")
                                .tooltip("Let INSERT, UPDATE and DELETE through, on the project's own database only")
                                .map(|b| ui::chosen(b, self.allow, cx))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.allow = !this.allow;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        div()
                            .text_xs()
                            .map(|d| match self.allow {
                                true => d
                                    .text_color(theme.warning)
                                    .child("Statements change the database for good."),
                                false => d
                                    .text_color(theme.muted_foreground)
                                    .child(format!("Reads only: at most {MOST} rows, 10 seconds.")),
                            }),
                    ),
            )
    }

    fn structure(&self, t: &Table, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let row = || {
            div()
                .flex()
                .gap_3()
                .px_3()
                .py_1()
                .border_b_1()
                .border_color(theme.border.opacity(0.5))
        };
        let cell = |w: f32| div().w(px(w)).flex_shrink_0().truncate();
        let columns = t.columns.iter().enumerate().map(|(i, c)| {
            let to = c.to.clone().map(|to| {
                let label = format!("→ {to}");
                div()
                    .id(("goes", i))
                    .text_color(theme.link)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open(&to, View::default(), window, cx);
                        this.columns = true;
                    }))
            });
            row()
                .child(
                    cell(180.)
                        .font_weight(FontWeight::MEDIUM)
                        .child(c.name.clone()),
                )
                .child(cell(170.).text_color(muted).child(c.ty.clone()))
                .child(cell(80.).text_color(muted).child(match c.nullable {
                    true => "optional",
                    false => "",
                }))
                .child(cell(130.).children(to))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(muted)
                        .children(c.default.clone().map(|d| format!("default {d}"))),
                )
        });
        let columns: Vec<_> = columns.collect();
        div()
            .id("structure")
            .size_full()
            .overflow_y_scroll()
            .text_sm()
            .children(columns)
            .when(!t.checks.is_empty(), |d| {
                d.child(ui::heading("Checks").px_3())
                    .children(t.checks.iter().map(|c| {
                        div()
                            .px_3()
                            .py_0p5()
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(muted)
                            .child(c.clone())
                    }))
            })
            .into_any_element()
    }

    /// The record picked in the grid: its fields, and what names it.
    fn beside(&self, r: &Record, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let grid = self.grid.read(cx).delegate();
        let id = grid.id(r.row).cloned();
        let title = (self.table().and_then(Table::label))
            .and_then(|l| grid.page.columns.iter().position(|c| c == l))
            .and_then(|i| grid.value(r.row, i).cloned())
            .or(id.as_ref().map(|i| explore::short(i)))
            .unwrap_or_else(|| format!("Row {}", r.row + 1));
        let values = grid.page.rows.get(r.row)?;
        type Field = (String, Option<String>, Option<(String, String, String)>);
        let fields: Vec<Field> = (grid.page.columns.iter().zip(values).enumerate())
            .map(|(i, (name, value))| {
                let to = grid.named(r.row, i).map(|(id, n)| {
                    let shown = n.label.clone().unwrap_or_else(|| explore::short(id));
                    (n.table.clone(), id.clone(), shown)
                });
                (name.clone(), value.clone(), to)
            })
            .collect();
        let link = |id: ElementId, text: String| {
            div()
                .id(id)
                .text_color(theme.link)
                .cursor_pointer()
                .hover(|s| s.underline())
                .child(text)
        };
        let fields: Vec<_> = fields
            .into_iter()
            .enumerate()
            .map(|(i, (name, value, to))| {
                let shown = match (to, value) {
                    (Some((table, id, shown)), _) => link(("field", i).into(), shown)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.follow(&table, "id", id.clone(), window, cx)
                        }))
                        .into_any_element(),
                    (None, Some(v)) => div().child(v).into_any_element(),
                    (None, None) => div()
                        .italic()
                        .text_color(muted.opacity(0.6))
                        .child("NULL")
                        .into_any_element(),
                };
                div()
                    .child(div().text_xs().text_color(muted).child(name))
                    .child(div().text_sm().min_w_0().child(shown))
            })
            .collect();
        let around = match (&r.around, id) {
            (Some(Ok(found)), Some(id)) if !found.is_empty() => {
                let rows: Vec<_> =
                    (found.iter().enumerate())
                        .map(|(i, (table, column, n))| {
                            let (t, c, id) = (table.clone(), column.clone(), id.clone());
                            div()
                                .flex()
                                .gap_2()
                                .text_sm()
                                .child(link(("around", i).into(), table.clone()).on_click(
                                    cx.listener(move |this, _, window, cx| {
                                        this.follow(&t, &c, id.clone(), window, cx)
                                    }),
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(column.clone()),
                                )
                                .child(div().text_color(muted).child(grouped(*n)))
                        })
                        .collect();
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(ui::heading("Referenced by"))
                        .children(rows),
                )
            }
            (Some(Err(e)), _) => Some(div().text_sm().text_color(theme.danger).child(e.clone())),
            _ => None,
        };
        Some(
            div()
                .id("record")
                .w(px(270.))
                .flex_shrink_0()
                .h_full()
                .overflow_y_scroll()
                .border_l_1()
                .border_color(theme.border)
                .p_3()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_2()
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
                                .small()
                                .ghost()
                                .icon(IconName::Close)
                                .tooltip("Close the record")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.record = None;
                                    this.grid.update(cx, |g, cx| g.clear_selection(cx));
                                    cx.notify();
                                })),
                        ),
                )
                .children(fields)
                .children(around)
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
}

impl Render for ExplorerView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let note = match self.on_fixtures {
            true => None,
            false => self.database.read(cx).message(),
        }
        .or(Some(self.note.clone()).filter(|n| !n.is_empty()));
        let body = if self.conn(cx).is_none() && !self.on_fixtures {
            self.nothing(cx)
        } else {
            let main = match (self.table(), &self.error) {
                (_, Some(e)) => div()
                    .p_4()
                    .text_sm()
                    .text_color(theme.danger)
                    .child(e.clone())
                    .into_any_element(),
                (Some(t), _) if self.columns => {
                    let t = t.clone();
                    self.structure(&t, cx)
                }
                _ => DataTable::new(&self.grid)
                    .stripe(false)
                    .bordered(false)
                    .small()
                    .into_any_element(),
            };
            let record = match (&self.record, self.columns) {
                (Some(r), false) => self.beside(r, cx),
                _ => None,
            };
            div()
                .size_full()
                .flex()
                .flex_col()
                .children(self.waiting(cx))
                .child(self.header(cx))
                .when(self.show_sql, |d| d.child(self.editor(cx)))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .child(div().flex_1().min_w_0().h_full().child(main))
                        .children(record),
                )
                .children(note.map(|n| {
                    div()
                        .px_3()
                        .py_1()
                        .border_t_1()
                        .border_color(theme.border)
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(n)
                }))
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .child(self.list(cx))
            .child(div().flex_1().min_w_0().h_full().child(body))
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

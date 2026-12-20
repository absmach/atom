//! A terminal in the window: a program on a pseudo-terminal, emulated by
//! `alacritty_terminal` and drawn by GPUI, one row of cells at a time.

use alacritty_terminal::event::{Event as TermEvent, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{viewport_to_point, Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use futures::StreamExt as _;
use gpui_kit::component::theme::ActiveTheme as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

const FONT_SIZE: f32 = 13.;

#[derive(Clone)]
struct Listener(UnboundedSender<TermEvent>);

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        let _ = self.0.unbounded_send(event);
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Size {
    cols: usize,
    lines: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

pub enum TerminalEvent {
    Exited,
    /// The program named its window; empty when it took the name back.
    Title(String),
    /// The program rang the bell: it is done, or waits for an answer.
    Bell,
}

pub struct Command {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: HashMap<String, String>,
}

pub struct TerminalView {
    term: Arc<FairMutex<Term<Listener>>>,
    sender: EventLoopSender,
    focus: FocusHandle,
    /// Where the cells are drawn, and the size of one.
    cells: Rc<Cell<(Bounds<Pixels>, gpui_kit::Size<Pixels>)>>,
    /// Part of a line the wheel has turned, until it makes a whole one.
    turned: f32,
    /// The cell the left button was last told at, while it is down.
    pressed: Option<(usize, usize)>,
    /// The left button is down on text being selected.
    selecting: bool,
    /// The theme's colours, for a program that asks for them.
    colors: (Hsla, Hsla),
    pub exited: bool,
    _events: Task<()>,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// A started program, before it has a view.
pub struct Started {
    term: Arc<FairMutex<Term<Listener>>>,
    sender: EventLoopSender,
    events: UnboundedReceiver<TermEvent>,
}

/// Start `cmd` on a new pseudo-terminal.
pub fn start(cmd: Command) -> std::io::Result<Started> {
    {
        let size = Size {
            cols: 80,
            lines: 24,
        };
        let options = tty::Options {
            shell: Some(tty::Shell::new(cmd.program, cmd.args)),
            working_directory: Some(cmd.cwd),
            drain_on_exit: true,
            env: cmd.env,
        };
        let pty = tty::new(&options, window_size(size, 8., 16.), 0)?;
        let (tx, rx) = unbounded();
        let listener = Listener(tx);
        let term = Arc::new(FairMutex::new(Term::new(
            Config::default(),
            &size,
            listener.clone(),
        )));
        let event_loop = EventLoop::new(term.clone(), listener, pty, true, false)?;
        let sender = event_loop.channel();
        event_loop.spawn();
        Ok(Started {
            term,
            sender,
            events: rx,
        })
    }
}

impl TerminalView {
    pub fn new(started: Started, cx: &mut Context<Self>) -> Self {
        let Started {
            term,
            sender,
            events: mut rx,
        } = started;
        let events = cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.next().await {
                let alive = this.update(cx, |t, cx| t.event(ev, cx));
                if alive.is_err() {
                    break;
                }
            }
        });
        Self {
            term,
            sender,
            focus: cx.focus_handle(),
            cells: Rc::default(),
            turned: 0.,
            pressed: None,
            selecting: false,
            colors: (cx.theme().foreground, cx.theme().background),
            exited: false,
            _events: events,
        }
    }

    fn event(&mut self, ev: TermEvent, cx: &mut Context<Self>) {
        match ev {
            TermEvent::Wakeup => cx.notify(),
            TermEvent::PtyWrite(s) => self.write(s.into_bytes()),
            TermEvent::ClipboardStore(_, s) => cx.write_to_clipboard(ClipboardItem::new_string(s)),
            TermEvent::Title(title) => cx.emit(TerminalEvent::Title(title)),
            TermEvent::Bell => cx.emit(TerminalEvent::Bell),
            // Programs ask for the colours to tell a dark theme from a light
            // one: 256 is the text, 257 the background, 258 the cursor.
            TermEvent::ColorRequest(i, answer) => {
                let (fg, bg) = self.colors;
                let c = match i {
                    257 => bg,
                    0..=255 => indexed(i as u8),
                    _ => fg,
                };
                let c = Rgba::from(c);
                let to = |v: f32| (v * 255.).round() as u8;
                let rgb = Rgb {
                    r: to(c.r),
                    g: to(c.g),
                    b: to(c.b),
                };
                self.write(answer(rgb).into_bytes());
            }
            TermEvent::ResetTitle => cx.emit(TerminalEvent::Title(String::new())),
            TermEvent::ChildExit(_) | TermEvent::Exit => {
                if !self.exited {
                    self.exited = true;
                    cx.emit(TerminalEvent::Exited);
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    pub fn write(&self, bytes: impl Into<std::borrow::Cow<'static, [u8]>>) {
        let _ = self.sender.send(Msg::Input(bytes.into()));
    }

    /// Type text into the program, as a paste when it asked for that.
    pub fn paste(&self, text: &str) {
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        let s = if bracketed {
            format!("\x1b[200~{text}\x1b[201~")
        } else {
            text
        };
        self.write(s.into_bytes());
    }

    fn key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let m = k.modifiers;
        if (m.control && m.shift || m.platform) && k.key == "c" {
            if let Some(text) = self.term.lock().selection_to_string() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            cx.stop_propagation();
            return;
        }
        if m.control && m.shift && k.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                self.paste(&text);
            }
            cx.stop_propagation();
            return;
        }
        let app_cursor = self.term.lock().mode().contains(TermMode::APP_CURSOR);
        if let Some(bytes) = key_bytes(k, app_cursor) {
            let mut t = self.term.lock();
            t.scroll_display(Scroll::Bottom);
            t.selection = None;
            drop(t);
            self.write(bytes);
            cx.stop_propagation();
        }
    }

    /// The column and row of the cell at a place in the window, or the
    /// nearest one.
    fn cell_at(&self, at: Point<Pixels>) -> (usize, usize) {
        let (bounds, cell) = self.cells.get();
        let at = at - bounds.origin;
        let t = self.term.lock();
        let within = |v: f32, n: usize| (v.max(0.) as usize).min(n.saturating_sub(1));
        (
            within(at.x / cell.width, t.columns()),
            within(at.y / cell.height, t.screen_lines()),
        )
    }

    /// The grid point of a cell on the screen.
    fn grid_point(&self, (col, row): (usize, usize)) -> GridPoint {
        let offset = self.term.lock().grid().display_offset();
        viewport_to_point(offset, GridPoint::new(row, Column(col)))
    }

    /// The link under a cell: one the program marked, or a URL in the text.
    fn link_at(&self, at: (usize, usize)) -> Option<String> {
        let point = self.grid_point(at);
        let t = self.term.lock();
        let row = &t.grid()[point.line];
        if let Some(link) = row[point.column].hyperlink() {
            return Some(link.uri().to_string());
        }
        let text: String = (0..t.columns()).map(|c| row[Column(c)].c).collect();
        url_at(&text, point.column.0)
    }

    /// Ctrl-click (Cmd on macOS) opens a link; otherwise the left button
    /// goes to a program that asked for the mouse, or selects text. With
    /// Shift it always selects.
    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let at = self.cell_at(ev.position);
        if ev.modifiers.secondary(cx) {
            if let Some(url) = self.link_at(at) {
                cx.open_url(&url);
                return;
            }
        }
        let mode = *self.term.lock().mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !ev.modifiers.shift {
            self.pressed = Some(at);
            self.write(mouse_bytes(0, true, mode, at.0, at.1));
            return;
        }
        let ty = match ev.click_count {
            2 => SelectionType::Semantic,
            n if n >= 3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        let point = self.grid_point(at);
        self.term.lock().selection = Some(Selection::new(ty, point, Side::Left));
        self.selecting = true;
        cx.notify();
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let at = self.cell_at(ev.position);
        if self.selecting {
            let point = self.grid_point(at);
            if let Some(sel) = self.term.lock().selection.as_mut() {
                sel.update(point, Side::Right);
            }
            cx.notify();
            return;
        }
        let mode = *self.term.lock().mode();
        let drags = mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION);
        if drags && self.pressed.is_some_and(|was| was != at) {
            self.pressed = Some(at);
            self.write(mouse_bytes(32, true, mode, at.0, at.1));
        }
    }

    fn mouse_up(&mut self, ev: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.selecting) {
            // As in other terminals on Linux: the selection is the primary
            // one, pasted with the middle button.
            let mut t = self.term.lock();
            match t.selection_to_string().filter(|s| !s.is_empty()) {
                Some(text) => cx.write_to_primary(ClipboardItem::new_string(text)),
                None => t.selection = None,
            }
            cx.notify();
            return;
        }
        let mode = *self.term.lock().mode();
        if self.pressed.take().is_some() && mode.intersects(TermMode::MOUSE_MODE) {
            let (col, row) = self.cell_at(ev.position);
            self.write(mouse_bytes(0, false, mode, col, row));
        }
    }

    /// Files dropped on the terminal are typed as their paths, as a shell
    /// quotes them.
    fn dropped(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let quoted: Vec<String> = paths.paths().iter().map(|p| quote(p)).collect();
        self.paste(&format!("{} ", quoted.join(" ")));
        window.focus(&self.focus, cx);
    }

    fn scroll(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.turned += f32::from(ev.delta.pixel_delta(px(FONT_SIZE * 1.3)).y) / (FONT_SIZE * 1.3);
        let n = self.turned.trunc() as i32;
        if n == 0 {
            return;
        }
        self.turned -= n as f32;
        cx.stop_propagation();
        let mode = *self.term.lock().mode();
        let (col, row) = self.cell_at(ev.position);
        // With Shift, always the terminal's own history.
        match wheel_bytes(n, mode, col, row).filter(|_| !ev.modifiers.shift) {
            Some(bytes) => self.write(bytes),
            None => {
                self.term.lock().scroll_display(Scroll::Delta(n));
                cx.notify();
            }
        }
    }
}

impl Drop for TerminalView {
    fn drop(&mut self) {
        let _ = self.sender.send(Msg::Shutdown);
    }
}

fn window_size(s: Size, cw: f32, ch: f32) -> WindowSize {
    WindowSize {
        num_lines: s.lines as u16,
        num_cols: s.cols as u16,
        cell_width: cw as u16,
        cell_height: ch as u16,
    }
}

/// What a mouse button pressed or released over a cell sends to a program.
fn mouse_bytes(button: u8, down: bool, mode: TermMode, col: usize, row: usize) -> Vec<u8> {
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if down { 'M' } else { 'm' };
        return format!("\x1b[<{button};{};{}{end}", col + 1, row + 1).into_bytes();
    }
    // A byte each, from 32 up: cells further out cannot be told, nor which
    // button was released.
    let at = |v: usize| (v + 33).min(255) as u8;
    let button = if down { button } else { 3 };
    vec![0x1b, b'[', b'M', 32 + button, at(col), at(row)]
}

/// What turning the wheel `n` lines up (or down, below zero) over a cell sends
/// to a program that scrolls by itself: wheel buttons when it asked for the
/// mouse, as agents do, arrow keys when it only fills the screen, as `less`
/// does. None when the terminal scrolls its history.
fn wheel_bytes(n: i32, mode: TermMode, col: usize, row: usize) -> Option<Vec<u8>> {
    let times = n.unsigned_abs() as usize;
    if mode.intersects(TermMode::MOUSE_MODE) {
        let button = if n > 0 { 64 } else { 65 };
        let one = mouse_bytes(button, true, mode, col, row);
        return Some(one.repeat(times));
    }
    if !mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
        return None;
    }
    let lead = if mode.contains(TermMode::APP_CURSOR) {
        "\x1bO"
    } else {
        "\x1b["
    };
    let key = if n > 0 { "A" } else { "B" };
    Some(format!("{lead}{key}").repeat(times).into_bytes())
}

/// The bytes a key sends to a terminal program.
fn key_bytes(k: &Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let m = k.modifiers;
    let csi = |s: &str| {
        let lead = if app_cursor { "\x1bO" } else { "\x1b[" };
        format!("{lead}{s}").into_bytes()
    };
    // With Shift, Alt or Ctrl, cursor keys carry xterm's modifier parameter
    // (Ctrl+Left is `ESC [1;5D`), which shells and agents read as moving by
    // word or to the end of the line.
    let code = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.control as u8;
    if code > 1 {
        let modified = match k.key.as_str() {
            "up" => Some(format!("\x1b[1;{code}A")),
            "down" => Some(format!("\x1b[1;{code}B")),
            "right" => Some(format!("\x1b[1;{code}C")),
            "left" => Some(format!("\x1b[1;{code}D")),
            "home" => Some(format!("\x1b[1;{code}H")),
            "end" => Some(format!("\x1b[1;{code}F")),
            "delete" => Some(format!("\x1b[3;{code}~")),
            "pageup" => Some(format!("\x1b[5;{code}~")),
            "pagedown" => Some(format!("\x1b[6;{code}~")),
            _ => None,
        };
        if let Some(s) = modified {
            return Some(s.into_bytes());
        }
    }
    let named: Option<Vec<u8>> = match k.key.as_str() {
        "enter" if m.shift || m.alt => Some(b"\x1b\r".to_vec()),
        "enter" => Some(b"\r".to_vec()),
        "backspace" if m.control || m.alt => Some(b"\x1b\x7f".to_vec()),
        "backspace" => Some(b"\x7f".to_vec()),
        "tab" if m.shift => Some(b"\x1b[Z".to_vec()),
        "tab" => Some(b"\t".to_vec()),
        "escape" => Some(b"\x1b".to_vec()),
        "up" => Some(csi("A")),
        "down" => Some(csi("B")),
        "right" => Some(csi("C")),
        "left" => Some(csi("D")),
        "home" => Some(csi("H")),
        "end" => Some(csi("F")),
        "pageup" => Some(b"\x1b[5~".to_vec()),
        "pagedown" => Some(b"\x1b[6~".to_vec()),
        "delete" => Some(b"\x1b[3~".to_vec()),
        "insert" => Some(b"\x1b[2~".to_vec()),
        "space" if m.control => Some(vec![0]),
        _ => None,
    };
    if named.is_some() {
        return named;
    }
    if m.control && !m.alt {
        let c = k.key.chars().next()?;
        if k.key.len() == 1 && c.is_ascii_alphabetic() {
            return Some(vec![(c.to_ascii_lowercase() as u8) - b'a' + 1]);
        }
        return match c {
            '[' => Some(vec![0x1b]),
            '\\' => Some(vec![0x1c]),
            ']' => Some(vec![0x1d]),
            _ => None,
        };
    }
    let text = k
        .key_char
        .clone()
        .or_else(|| (k.key.chars().count() == 1).then(|| k.key.clone()))?;
    if m.platform {
        return None;
    }
    let mut out = Vec::new();
    if m.alt {
        out.push(0x1b);
    }
    out.extend_from_slice(text.as_bytes());
    Some(out)
}

/// The URL in `line` that covers column `col`, without the punctuation a
/// sentence puts around it.
fn url_at(line: &str, col: usize) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    let stop = |c: &char| c.is_whitespace() || "<>\"'`".contains(*c);
    let start = chars[..col.min(chars.len())]
        .iter()
        .rposition(stop)
        .map_or(0, |i| i + 1);
    let end = chars[start..]
        .iter()
        .position(stop)
        .map_or(chars.len(), |i| start + i);
    let word: String = chars[start..end].iter().collect();
    let at = ["https://", "http://", "file://"]
        .iter()
        .filter_map(|p| word.find(p))
        .min()?;
    let mut url = &word[at..];
    // A closing bracket ends the URL only when it has no opening one.
    while let Some(last) = url.chars().last() {
        let open = match last {
            ')' => '(',
            ']' => '[',
            _ => '\0',
        };
        let unmatched = open != '\0' && url.matches(last).count() > url.matches(open).count();
        if ".,;:!?".contains(last) || unmatched {
            url = &url[..url.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    (url.len() > 8 && start + word[..at].chars().count() <= col).then(|| url.to_string())
}

/// A path as a shell reads it back: quoted when it has to be.
fn quote(path: &std::path::Path) -> String {
    let p = path.display().to_string();
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+@%:,".contains(c);
    if !p.is_empty() && p.chars().all(plain) {
        p
    } else {
        format!("'{}'", p.replace('\'', "'\\''"))
    }
}

/// The 256 xterm colours, with the 16 named ones in a palette that suits a
/// dark theme.
fn indexed(i: u8) -> Hsla {
    const ANSI: [u32; 16] = [
        0x1d1f21, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xc5c8c6, 0x666666,
        0xff7a85, 0xb5e890, 0xffd68a, 0x82c4ff, 0xde9bf0, 0x7fd4de, 0xffffff,
    ];
    let hex = match i {
        0..16 => ANSI[i as usize],
        16..232 => {
            let i = i - 16;
            let v = |n: u8| if n == 0 { 0 } else { 55 + n as u32 * 40 };
            (v(i / 36) << 16) | (v((i / 6) % 6) << 8) | v(i % 6)
        }
        _ => {
            let g = 8 + (i as u32 - 232) * 10;
            (g << 16) | (g << 8) | g
        }
    };
    rgb(hex).into()
}

fn color(c: Color, fg: Hsla, bg: Hsla) -> Hsla {
    match c {
        Color::Spec(c) => rgb(((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32).into(),
        Color::Indexed(i) => indexed(i),
        Color::Named(n) => match n {
            NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::Cursor => fg,
            NamedColor::Background => bg,
            NamedColor::DimForeground => fg.opacity(0.7),
            n if (n as usize) < 16 => indexed(n as u8),
            // Dim colours follow the bright ones in the enum.
            n => indexed((n as usize).saturating_sub(NamedColor::DimBlack as usize) as u8)
                .opacity(0.7),
        },
    }
}

/// One stretch of a row in a single style, starting at `col`.
#[derive(Clone)]
struct Run {
    col: usize,
    text: String,
    fg: Hsla,
    bold: bool,
    italic: bool,
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, bg, mono) = (
            theme.foreground,
            theme.background,
            theme.mono_font_family.clone(),
        );
        let selection = theme.selection;
        self.colors = (fg, bg);
        let focused = self.focus.is_focused(window);
        let (term, sender, cells) = (self.term.clone(), self.sender.clone(), self.cells.clone());
        let surface = canvas(
            {
                let (mono, term) = (mono.clone(), term.clone());
                move |bounds, window, _| {
                    let font_size = px(FONT_SIZE);
                    let run = TextRun {
                        len: 1,
                        font: font(mono),
                        color: fg,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let cw = window
                        .text_system()
                        .shape_line("M".into(), font_size, &[run], None)
                        .width;
                    let ch = font_size * 1.3;
                    cells.set((bounds, size(cw, ch)));
                    let size = Size {
                        cols: (f32::from(bounds.size.width) / f32::from(cw))
                            .floor()
                            .max(2.) as usize,
                        lines: (f32::from(bounds.size.height) / f32::from(ch))
                            .floor()
                            .max(1.) as usize,
                    };
                    let mut t = term.lock();
                    if t.columns() != size.cols || t.screen_lines() != size.lines {
                        t.resize(size);
                        let _ = sender.send(Msg::Resize(window_size(
                            size,
                            f32::from(cw),
                            f32::from(ch),
                        )));
                    }
                    (cw, ch)
                }
            },
            move |bounds, (cw, ch), window, cx| {
                let t = term.lock();
                let content = t.renderable_content();
                let offset = content.display_offset as i32;
                let cursor = content.cursor.point;
                let show_cursor = content.mode.contains(TermMode::SHOW_CURSOR) && offset == 0;
                let selected = content.selection;
                let mut rows: Vec<Vec<Run>> = vec![Vec::new(); t.screen_lines()];
                for cell in content.display_iter {
                    let row = cell.point.line.0 + offset;
                    let col = cell.point.column.0;
                    if row < 0 || row as usize >= rows.len() {
                        continue;
                    }
                    let c = cell.cell;
                    if c.flags
                        .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                    {
                        continue;
                    }
                    let (mut f, mut b) = (color(c.fg, fg, bg), color(c.bg, fg, bg));
                    if c.flags.contains(Flags::INVERSE) {
                        std::mem::swap(&mut f, &mut b);
                    }
                    if c.flags.contains(Flags::DIM) {
                        f = f.opacity(0.7);
                    }
                    if selected.is_some_and(|s| s.contains(cell.point)) {
                        b = selection;
                    }
                    let origin = point(
                        bounds.origin.x + cw * col as f32,
                        bounds.origin.y + ch * row as f32,
                    );
                    let wide = c.flags.contains(Flags::WIDE_CHAR);
                    if b != bg {
                        let w = if wide { cw * 2. } else { cw };
                        window.paint_quad(fill(Bounds::new(origin, size(w, ch)), b));
                    }
                    let ch_ = if c.flags.contains(Flags::HIDDEN) {
                        ' '
                    } else {
                        c.c
                    };
                    let (bold, italic) = (
                        c.flags.contains(Flags::BOLD),
                        c.flags.contains(Flags::ITALIC),
                    );
                    let runs = &mut rows[row as usize];
                    match runs.last_mut() {
                        // Continue the run unless the style changes or a wide
                        // character broke the column grid.
                        Some(r)
                            if r.fg == f
                                && r.bold == bold
                                && r.italic == italic
                                && r.col + r.text.chars().count() == col =>
                        {
                            r.text.push(ch_)
                        }
                        _ => runs.push(Run {
                            col,
                            text: ch_.to_string(),
                            fg: f,
                            bold,
                            italic,
                        }),
                    }
                    if wide {
                        // The next glyph starts two cells on: end the run here.
                        runs.push(Run {
                            col: col + 2,
                            text: String::new(),
                            fg: f,
                            bold,
                            italic,
                        });
                    }
                }
                for (row, runs) in rows.into_iter().enumerate() {
                    for r in runs {
                        if r.text.trim().is_empty() {
                            continue;
                        }
                        let f = Font {
                            weight: if r.bold {
                                FontWeight::BOLD
                            } else {
                                FontWeight::NORMAL
                            },
                            style: if r.italic {
                                FontStyle::Italic
                            } else {
                                FontStyle::Normal
                            },
                            ..font(mono.clone())
                        };
                        let run = TextRun {
                            len: r.text.len(),
                            font: f,
                            color: r.fg,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let line = window.text_system().shape_line(
                            r.text.into(),
                            px(FONT_SIZE),
                            &[run],
                            Some(cw),
                        );
                        let at = point(
                            bounds.origin.x + cw * r.col as f32,
                            bounds.origin.y + ch * row as f32,
                        );
                        let _ = line.paint(at, ch, TextAlign::Left, None, window, cx);
                    }
                }
                if show_cursor {
                    let at = point(
                        bounds.origin.x + cw * cursor.column.0 as f32,
                        bounds.origin.y + ch * (cursor.line.0 + offset) as f32,
                    );
                    let b = Bounds::new(at, size(cw, ch));
                    if focused {
                        window.paint_quad(fill(b, fg.opacity(0.55)));
                    } else {
                        window.paint_quad(outline(b, fg.opacity(0.6), BorderStyle::Solid));
                    }
                }
            },
        )
        .size_full();
        div()
            .id("terminal")
            .key_context("Terminal")
            .track_focus(&self.focus)
            .size_full()
            .p_1()
            .bg(bg)
            .on_key_down(cx.listener(Self::key_down))
            .on_scroll(cx.listener(Self::scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_drop(cx.listener(Self::dropped))
            .child(surface)
    }
}

#[cfg(test)]
mod tests {
    use super::{key_bytes, mouse_bytes, wheel_bytes, Keystroke, TermMode};

    fn key(s: &'static str) -> Keystroke {
        Keystroke::parse(s).unwrap()
    }

    #[test]
    fn a_click_finds_the_url_under_it() {
        let line = "see (https://example.com/a_(b)?q=1). and http://x.io/p, done";
        let first = super::url_at(line, 10);
        assert_eq!(first.as_deref(), Some("https://example.com/a_(b)?q=1"));
        assert_eq!(super::url_at(line, 45).as_deref(), Some("http://x.io/p"));
        assert_eq!(super::url_at(line, 1), None);
        assert_eq!(super::url_at("(https://a.b/c)", 0), None);
        assert_eq!(
            super::url_at("<https://a.b/c>", 5).as_deref(),
            Some("https://a.b/c")
        );
    }

    #[test]
    fn a_dropped_path_is_quoted_as_a_shell_reads_it() {
        use std::path::Path;
        assert_eq!(super::quote(Path::new("/tmp/a-b_c.png")), "/tmp/a-b_c.png");
        assert_eq!(
            super::quote(Path::new("/tmp/my shot.png")),
            "'/tmp/my shot.png'"
        );
        assert_eq!(super::quote(Path::new("/tmp/it's")), "'/tmp/it'\\''s'");
    }

    #[test]
    fn the_wheel_goes_to_a_program_that_scrolls_by_itself() {
        let agent = TermMode::ALT_SCREEN | TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(
            wheel_bytes(2, agent, 4, 0).unwrap(),
            b"\x1b[<64;5;1M\x1b[<64;5;1M"
        );
        assert_eq!(wheel_bytes(-1, agent, 4, 0).unwrap(), b"\x1b[<65;5;1M");
        let less = TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL;
        assert_eq!(wheel_bytes(-2, less, 0, 0).unwrap(), b"\x1b[B\x1b[B");
        // A shell keeps its history in the terminal.
        assert!(wheel_bytes(1, TermMode::ALTERNATE_SCROLL, 0, 0).is_none());
    }

    #[test]
    fn a_click_is_told_as_pressed_and_released() {
        let sgr = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(mouse_bytes(0, true, sgr, 4, 0), b"\x1b[<0;5;1M");
        assert_eq!(mouse_bytes(0, false, sgr, 4, 0), b"\x1b[<0;5;1m");
        let old = TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(mouse_bytes(0, true, old, 4, 0), b"\x1b[M %!");
        assert_eq!(mouse_bytes(0, false, old, 4, 0), b"\x1b[M#%!");
    }

    #[test]
    fn ctrl_arrows_move_by_word() {
        assert_eq!(key_bytes(&key("ctrl-left"), false).unwrap(), b"\x1b[1;5D");
        assert_eq!(key_bytes(&key("ctrl-right"), true).unwrap(), b"\x1b[1;5C");
        assert_eq!(key_bytes(&key("alt-left"), false).unwrap(), b"\x1b[1;3D");
        assert_eq!(key_bytes(&key("left"), false).unwrap(), b"\x1b[D");
        assert_eq!(key_bytes(&key("left"), true).unwrap(), b"\x1bOD");
        assert_eq!(key_bytes(&key("ctrl-c"), false).unwrap(), vec![3]);
    }
}

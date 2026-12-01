//! 명령창 화면. 터미널 아래쪽 몇 줄만 차지한다(ratatui 의 inline viewport).
//!
//!     (위쪽: 지금까지의 출력 — 터미널 스크롤에 그대로 쌓인다)
//!     ────────────────────────────────
//!     > 입력 줄
//!       /help   명령 목록              ← `/` 를 치면 뜨는 목록(또는 세션 고르기 목록)
//!     세션 3cd9fe47 · 3번째 · 모델 …   ← 상태 줄(실행 중에는 경과 시간·토큰이 계속 바뀐다)
//!
//! - `Ui`     화면 그리기: 출력은 `print` 로 위쪽에 밀어 넣고, 아래 영역은 `draw` 로 매번 다시 그린다.
//! - `Editor` 입력 줄 편집과 `/` 명령 목록(키 하나를 받아 상태를 바꾼다. 그리지는 않는다).
//!
//! 입력이 화면 폭보다 길면 줄을 넘기지 않고 옆으로 밀어서 보여 준다. 여러 줄 붙여넣기는 한 입력이다(줄바꿈은 ⏎).
use std::io::{self, Stdout, Write};

use crossterm::cursor::MoveTo;
use crossterm::event::{DisableBracketedPaste, EnableBracketedPaste, KeyCode, KeyEvent, KeyModifiers};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use crossterm::{execute, queue};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use ratatui::{Terminal, TerminalOptions, Viewport};
use unicode_width::UnicodeWidthChar;

/// 목록에 보여 줄 명령 하나. arg 가 비어 있으면 인자 없이 바로 실행되는 명령이다.
pub struct Command {
    pub name: &'static str,
    pub arg: &'static str,
    pub desc: &'static str,
}

/// 고르기 목록(세션 고르기 등). 떠 있는 동안에는 입력 줄 대신 이 목록이 키를 받는다.
pub struct Picker {
    pub hint: String,
    pub rows: Vec<String>,
    pub sel: usize,
}

const PROMPT: &str = "> ";
const MAX_ROWS: usize = 10; // 목록에 한 번에 보여 줄 최대 줄 수
const NAME_COLS: usize = 20; // 명령 목록에서 "명령 + 인자" 칸의 폭
const BASE_HEIGHT: u16 = 3; // 구분선 + 입력 줄 + 상태 줄

fn width(c: char) -> usize {
    c.width().unwrap_or(0)
}

fn text_width(text: &str) -> usize {
    text.chars().map(width).sum()
}

/// 화면에 찍을 글자. 줄바꿈·탭처럼 줄을 흐트러뜨리는 글자는 바꿔서 보여 준다.
fn shown(c: char) -> char {
    match c {
        '\n' => '⏎',
        c if c.is_control() => ' ',
        c => c,
    }
}

/// 문자열을 화면 폭 cols 칸 안으로 자른다.
fn fit(text: &str, cols: usize) -> String {
    let mut used = 0;
    let mut out = String::new();
    for c in text.chars() {
        if used + width(c) > cols {
            break;
        }
        used += width(c);
        out.push(c);
    }
    out
}

/// 문자열 뒤에 빈칸을 붙여 화면 폭 cols 칸으로 맞춘다(한글은 두 칸).
fn pad(text: &str, cols: usize) -> String {
    format!("{text}{}", " ".repeat(cols.saturating_sub(text_width(text))))
}

// ── 입력 줄 ────────────────────────────────────────────────────────────────────
/// 키 하나를 처리한 결과.
pub enum Key {
    /// 화면만 바뀜
    None,
    /// Enter — 입력 완료
    Submit(String),
    /// Ctrl+C
    Interrupt,
    /// 목록이 닫혀 있을 때의 Esc
    Escape,
    /// 빈 입력에서 Ctrl+D — 종료
    Close,
}

pub struct Editor {
    commands: &'static [Command],
    history: Vec<String>,
    buf: Vec<char>,
    cur: usize,          // 커서 위치(글자 단위)
    view: usize,         // 화면에 보이기 시작하는 글자 위치(긴 입력을 옆으로 밀 때)
    sel: usize,          // 명령 목록에서 고른 줄
    menu: bool,          // Esc 로 닫으면 false, 다시 글자를 고치면 true
    hist: Option<usize>, // 이전 입력을 넘겨 보는 중이면 그 위치
    draft: Vec<char>,    // 이전 입력을 보기 전에 치고 있던 것
}

impl Editor {
    pub fn new(commands: &'static [Command]) -> Self {
        Self { commands, history: Vec::new(), buf: Vec::new(), cur: 0, view: 0, sel: 0, menu: true, hist: None, draft: Vec::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn clear(&mut self) {
        self.buf.clear();
        self.cur = 0;
        self.view = 0;
        self.sel = 0;
        self.menu = true;
        self.hist = None;
    }

    /// 지금 입력에 맞는 명령들. `/` 로 시작하고 아직 빈칸(인자)을 치지 않았을 때만 목록을 보여 준다.
    fn matches(&self) -> Vec<&'static Command> {
        if !self.menu || self.buf.first() != Some(&'/') || self.buf.iter().any(|c| c.is_whitespace()) {
            return Vec::new();
        }
        let typed: String = self.buf.iter().collect();
        self.commands.iter().filter(|c| c.name.starts_with(&typed)).collect()
    }

    /// 붙여넣기: 여러 줄이어도 한 입력에 그대로 넣는다.
    pub fn paste(&mut self, text: &str) {
        for c in text.replace("\r\n", "\n").replace('\r', "\n").chars() {
            self.buf.insert(self.cur, c);
            self.cur += 1;
        }
        self.edited();
    }

    /// 글자를 고치면 목록을 다시 열고 첫 줄부터 고른다.
    fn edited(&mut self) {
        self.menu = true;
        self.sel = 0;
        self.hist = None;
    }

    fn submit(&mut self) -> Key {
        let text: String = self.buf.iter().collect();
        let line = text.trim();
        if !line.is_empty() && self.history.last().map(String::as_str) != Some(line) {
            self.history.push(line.to_string());
        }
        self.clear();
        Key::Submit(text)
    }

    pub fn key(&mut self, key: KeyEvent) -> Key {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let found = self.matches();
        self.sel = self.sel.min(found.len().saturating_sub(1));
        match key.code {
            KeyCode::Char('c') if ctrl => return Key::Interrupt,
            KeyCode::Char('d') if ctrl => {
                if self.buf.is_empty() {
                    return Key::Close;
                }
            }
            KeyCode::Enter => {
                if let Some(chosen) = found.get(self.sel) {
                    let typed: String = self.buf.iter().collect();
                    // 고른 명령이 인자를 받으면 이름만 채우고 계속 입력받는다. 이미 다 친 이름이면 그대로 실행한다.
                    if typed != chosen.name {
                        self.buf = chosen.name.chars().collect();
                        if !chosen.arg.is_empty() {
                            self.buf.push(' ');
                            self.cur = self.buf.len();
                            return Key::None;
                        }
                    }
                }
                return self.submit();
            }
            KeyCode::Tab => {
                if let Some(chosen) = found.get(self.sel) {
                    self.buf = chosen.name.chars().collect();
                    if !chosen.arg.is_empty() {
                        self.buf.push(' ');
                    }
                    self.cur = self.buf.len();
                }
            }
            KeyCode::Esc => {
                if found.is_empty() {
                    return Key::Escape;
                }
                self.menu = false;
            }
            KeyCode::Up if !found.is_empty() => self.sel = (self.sel + found.len() - 1) % found.len(),
            KeyCode::Down if !found.is_empty() => self.sel = (self.sel + 1) % found.len(),
            KeyCode::Up => {
                let next = match self.hist {
                    None if !self.history.is_empty() => Some(self.history.len() - 1),
                    Some(i) if i > 0 => Some(i - 1),
                    other => other,
                };
                if next != self.hist {
                    if self.hist.is_none() {
                        self.draft = self.buf.clone();
                    }
                    self.hist = next;
                    self.buf = self.history[next.unwrap_or(0)].chars().collect();
                    self.cur = self.buf.len();
                    self.menu = false; // 이전 입력을 넘겨 보는 동안에는 목록을 띄우지 않는다
                }
            }
            KeyCode::Down => {
                if let Some(i) = self.hist {
                    if i + 1 < self.history.len() {
                        self.hist = Some(i + 1);
                        self.buf = self.history[i + 1].chars().collect();
                    } else {
                        self.hist = None;
                        self.buf = std::mem::take(&mut self.draft);
                        self.menu = true;
                    }
                    self.cur = self.buf.len();
                }
            }
            KeyCode::Left => self.cur = self.cur.saturating_sub(1),
            KeyCode::Right => self.cur = (self.cur + 1).min(self.buf.len()),
            KeyCode::Home => self.cur = 0,
            KeyCode::End => self.cur = self.buf.len(),
            KeyCode::Char('a') if ctrl => self.cur = 0,
            KeyCode::Char('e') if ctrl => self.cur = self.buf.len(),
            KeyCode::Char('u') if ctrl => {
                self.buf.drain(..self.cur);
                self.cur = 0;
                self.edited();
            }
            KeyCode::Char('k') if ctrl => {
                self.buf.truncate(self.cur);
                self.edited();
            }
            KeyCode::Char('w') if ctrl => {
                // 커서 앞의 낱말 하나를 지운다
                let mut start = self.cur;
                while start > 0 && self.buf[start - 1].is_whitespace() {
                    start -= 1;
                }
                while start > 0 && !self.buf[start - 1].is_whitespace() {
                    start -= 1;
                }
                self.buf.drain(start..self.cur);
                self.cur = start;
                self.edited();
            }
            KeyCode::Backspace => {
                if self.cur > 0 {
                    self.cur -= 1;
                    self.buf.remove(self.cur);
                    self.edited();
                }
            }
            KeyCode::Delete => {
                if self.cur < self.buf.len() {
                    self.buf.remove(self.cur);
                    self.edited();
                }
            }
            KeyCode::Char(c) if !ctrl => {
                self.buf.insert(self.cur, c);
                self.cur += 1;
                self.edited();
            }
            _ => {}
        }
        Key::None
    }
}

impl Picker {
    pub fn new(hint: &str, rows: Vec<String>) -> Self {
        Self { hint: hint.to_string(), rows, sel: 0 }
    }

    pub fn up(&mut self) {
        self.sel = (self.sel + self.rows.len() - 1) % self.rows.len();
    }

    pub fn down(&mut self) {
        self.sel = (self.sel + 1) % self.rows.len();
    }
}

// ── 색이 든 글 → 화면 줄 ───────────────────────────────────────────────────────
/// 글 안의 색 표시(\x1b[..m)를 읽어 글자마다 모양을 붙이고, 화면 폭에 맞춰 여러 줄로 나눈다.
/// 지원하는 표시: 0 되돌림 · 1 굵게 · 2 흐리게 · 7 반전 · 31 빨강 · 32 초록 · 33 노랑 · 36 청록
fn styled_rows(text: &str, cols: usize) -> Vec<Line<'static>> {
    let cols = cols.max(4);
    let mut rows: Vec<Line<'static>> = Vec::new();
    let mut style = Style::default();
    for logical in text.split('\n') {
        let mut spans: Vec<Span<'static>> = Vec::new();
        let mut piece = String::new();
        let mut used = 0;
        let mut chars = logical.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                // 색 표시 하나를 읽는다: ESC [ 숫자;숫자 m
                if chars.peek() == Some(&'[') {
                    chars.next();
                    let mut code = String::new();
                    let mut last = ' ';
                    for d in chars.by_ref() {
                        if d.is_ascii_alphabetic() {
                            last = d;
                            break;
                        }
                        code.push(d);
                    }
                    if last == 'm' {
                        if !piece.is_empty() {
                            spans.push(Span::styled(std::mem::take(&mut piece), style));
                        }
                        for part in code.split(';') {
                            style = match part {
                                "" | "0" => Style::default(),
                                "1" => style.add_modifier(Modifier::BOLD),
                                "2" => style.add_modifier(Modifier::DIM),
                                "7" => style.add_modifier(Modifier::REVERSED),
                                "31" => style.fg(Color::Red),
                                "32" => style.fg(Color::Green),
                                "33" => style.fg(Color::Yellow),
                                "36" => style.fg(Color::Cyan),
                                _ => style,
                            };
                        }
                    }
                }
                continue;
            }
            let c = match c {
                '\t' => ' ',
                '\r' => continue,
                c if c.is_control() => continue,
                c => c,
            };
            if used + width(c) > cols {
                // 화면 폭을 넘으면 다음 줄로
                spans.push(Span::styled(std::mem::take(&mut piece), style));
                rows.push(Line::from(std::mem::take(&mut spans)));
                used = 0;
            }
            used += width(c);
            piece.push(c);
        }
        if !piece.is_empty() {
            spans.push(Span::styled(piece, style));
        }
        rows.push(Line::from(spans));
    }
    rows
}

// ── 화면 ───────────────────────────────────────────────────────────────────────
pub struct Ui {
    term: Terminal<CrosstermBackend<Stdout>>,
    height: u16,
}

fn open(height: u16) -> io::Result<Terminal<CrosstermBackend<Stdout>>> {
    Terminal::with_options(CrosstermBackend::new(io::stdout()), TerminalOptions { viewport: Viewport::Inline(height) })
}

impl Ui {
    /// 터미널을 "키 하나씩 받는 상태"로 바꾸고 아래쪽 영역을 잡는다.
    pub fn start() -> io::Result<Self> {
        enable_raw_mode()?;
        execute!(io::stdout(), EnableBracketedPaste)?;
        match open(BASE_HEIGHT) {
            Ok(term) => Ok(Self { term, height: BASE_HEIGHT }),
            Err(error) => {
                let _ = execute!(io::stdout(), DisableBracketedPaste);
                let _ = disable_raw_mode();
                Err(error)
            }
        }
    }

    fn cols(&self) -> usize {
        self.term.size().map(|s| s.width as usize).unwrap_or(80).max(20)
    }

    /// 아래 영역의 높이를 바꾼다(목록이 뜨고 닫힐 때). 지금 영역을 지우고 같은 자리에서 새 높이로 다시 잡는다.
    fn set_height(&mut self, height: u16) -> io::Result<()> {
        if height == self.height {
            return Ok(());
        }
        let top = self.term.get_frame().area().y;
        self.term.clear()?;
        let mut out = io::stdout();
        queue!(out, MoveTo(0, top))?;
        out.flush()?;
        self.term = open(height)?;
        self.height = height;
        Ok(())
    }

    /// 출력 한 덩어리를 아래 영역 위쪽에 밀어 넣는다(터미널 스크롤에 그대로 쌓인다).
    pub fn print(&mut self, text: &str) {
        let rows = styled_rows(text, self.cols());
        // 한 번에 너무 많이 넣지 않도록 화면 높이만큼씩 나눠 넣는다
        let step = self.term.size().map(|s| s.height as usize).unwrap_or(24).saturating_sub(self.height as usize).max(1);
        for chunk in rows.chunks(step) {
            let lines = chunk.to_vec();
            let _ = self.term.insert_before(lines.len() as u16, |buf| {
                Paragraph::new(lines).render(buf.area, buf);
                // 두 칸짜리 글자(한글 등) 바로 뒤 칸은 비워 둔다. 이 경로는 모든 칸을 그대로 내보내서,
                // 뒤 칸에 빈칸이 남아 있으면 글자 사이가 한 칸씩 벌어진다.
                let area = buf.area;
                for y in area.top()..area.bottom() {
                    for x in area.left()..area.right().saturating_sub(1) {
                        if text_width(buf[(x, y)].symbol()) == 2 {
                            buf[(x + 1, y)].set_symbol("");
                        }
                    }
                }
            });
        }
    }

    /// 아래 영역을 그린다: 구분선, 입력 줄(또는 고르기 안내), 목록, 상태 줄.
    pub fn draw(&mut self, editor: &mut Editor, picker: Option<&Picker>, status: &str) {
        // 목록에 보일 줄을 먼저 만든다(높이를 정해야 하므로)
        let cols = self.cols();
        let mut list: Vec<Line<'static>> = Vec::new();
        let picked = Style::default().add_modifier(Modifier::REVERSED);
        let dim = Style::default().add_modifier(Modifier::DIM);
        if let Some(picker) = picker {
            let first = (picker.sel + 1).saturating_sub(MAX_ROWS);
            for (i, row) in picker.rows.iter().enumerate().skip(first).take(MAX_ROWS) {
                let text = fit(&format!("{} {row}", if i == picker.sel { "▸" } else { " " }), cols - 1);
                list.push(Line::styled(text, if i == picker.sel { picked } else { Style::default() }));
            }
        } else {
            let found = editor.matches();
            editor.sel = editor.sel.min(found.len().saturating_sub(1));
            let first = (editor.sel + 1).saturating_sub(MAX_ROWS);
            for (i, command) in found.iter().enumerate().skip(first).take(MAX_ROWS) {
                let head = pad(&format!("{} {}", command.name, command.arg), NAME_COLS);
                let text = fit(&format!("{} {head} {}", if i == editor.sel { "▸" } else { " " }, command.desc), cols - 1);
                list.push(Line::styled(text, if i == editor.sel { picked } else { dim }));
            }
        }
        // 목록이 떠 있는 동안에는 높이를 고정해서(최대 줄 수) 글자를 칠 때마다 영역을 다시 잡지 않게 한다
        let height = if list.is_empty() { BASE_HEIGHT } else { BASE_HEIGHT + MAX_ROWS as u16 };
        if self.set_height(height).is_err() {
            return;
        }

        // 입력 줄: 커서가 보이도록 보이는 구간을 옆으로 민다
        let room = cols.saturating_sub(PROMPT.len() + 1).max(1);
        editor.view = editor.view.min(editor.cur);
        while editor.buf[editor.view..editor.cur].iter().map(|c| width(shown(*c))).sum::<usize>() > room {
            editor.view += 1;
        }
        let mut input = String::new();
        let mut used = 0;
        for c in &editor.buf[editor.view..] {
            let c = shown(*c);
            if used + width(c) > room {
                break;
            }
            used += width(c);
            input.push(c);
        }
        let cursor_col = PROMPT.len() + editor.buf[editor.view..editor.cur].iter().map(|c| width(shown(*c))).sum::<usize>();

        let first_line = match picker {
            Some(picker) => Line::styled(fit(&picker.hint, cols - 1), dim),
            None => Line::from(vec![Span::styled(PROMPT, Style::default().add_modifier(Modifier::BOLD)), Span::raw(input)]),
        };
        let status = Line::styled(fit(status, cols - 1), dim);
        let show_cursor = picker.is_none();
        let _ = self.term.draw(|frame| {
            let area = frame.area();
            let row = |i: u16| Rect { x: area.x, y: area.y + i, width: area.width, height: 1 };
            let mut lines = vec![Line::styled("─".repeat(area.width as usize), dim), first_line];
            lines.extend(list);
            lines.push(status);
            for (i, line) in lines.into_iter().enumerate().take(area.height as usize) {
                frame.render_widget(line, row(i as u16));
            }
            if show_cursor {
                frame.set_cursor_position(Position { x: area.x + cursor_col as u16, y: area.y + 1 });
            }
        });
    }

    /// 화면을 원래대로 돌려놓는다: 아래 영역을 지우고 커서를 그 자리에 둔다.
    pub fn close(&mut self) {
        let top = self.term.get_frame().area().y;
        let _ = self.term.clear();
        let _ = self.term.show_cursor();
        let mut out = io::stdout();
        let _ = queue!(out, MoveTo(0, top), DisableBracketedPaste);
        let _ = out.flush();
        let _ = disable_raw_mode();
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        // close 를 거치지 않고 끝나더라도 터미널이 키 하나씩 받는 상태로 남지 않게 한다
        let _ = execute!(io::stdout(), DisableBracketedPaste);
        let _ = disable_raw_mode();
    }
}

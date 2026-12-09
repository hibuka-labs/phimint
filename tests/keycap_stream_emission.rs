//! Keycap-cluster streaming emission regression.
//!
//! A model stream can split an emoji keycap cluster across deltas
//! (`"…### 1"` | `"️"` | `"⃣ `docs…"` — observed live in session
//! 20261130_0c5a7101). Each accumulated state renders through the real app
//! pipeline; the bytes `CrosstermBackend::draw` emits must land exactly where
//! the buffer says, at every frame. A stray `U+20E3` (combining enclosing
//! keycap) that reaches the terminal attaches to whatever glyph precedes the
//! cursor and paints a keycap box around it (or an empty box at a blank) —
//! the "small teal squares in the output pane" artifact. `frames.txt` cannot
//! catch these: the offscreen snapshot is the buffer, and the bug is buffer
//! vs physical terminal.
//!
//! The grid models the terminal behaviours the artifact depends on: grapheme
//! cluster widths (keycap sequences are 2 cells), wrap-pending autowrap at the
//! last column, and combining marks attaching to the previous glyph.

use phi_agent::{RuntimeEvent, SessionId};
use phi_agent_tui::app::{App, TuiEvent};
use phi_agent_tui::render;
use ratatui::Terminal;
use ratatui::backend::{Backend, CrosstermBackend, TestBackend};
use ratatui::buffer::Buffer;
use unicode_width::UnicodeWidthStr;

const W: u16 = 211;
const H: u16 = 40;

/// Wide-glyph continuation cell marker (`' '` = blank, this = covered by the
/// wide glyph in the cell to its left).
const CONT: char = '\u{0}';

/// xterm-semantics replay grid with grapheme clusters and combining marks.
struct Grid {
    cells: Vec<char>,
    /// Full cell text (may hold multi-char clusters / combining sequences).
    syms: Vec<String>,
    width: usize,
    height: usize,
    r: usize,
    c: usize,
    wrap_pending: bool,
    pending: String,
}

impl Grid {
    fn new(width: u16, height: u16) -> Self {
        let n = width as usize * height as usize;
        Self {
            cells: vec![' '; n],
            syms: vec![String::new(); n],
            width: width as usize,
            height: height as usize,
            r: 0,
            c: 0,
            wrap_pending: false,
            pending: String::new(),
        }
    }

    fn scroll(&mut self) {
        if self.r >= self.height {
            self.r = self.height - 1;
            let w = self.width;
            self.cells.drain(0..w);
            self.syms.drain(0..w);
            self.cells.extend(std::iter::repeat_n(' ', w));
            self.syms.extend(std::iter::repeat_n(String::new(), w));
        }
    }

    fn put(&mut self, sym: &str, w: usize) {
        if self.wrap_pending {
            self.wrap_pending = false;
            self.c = 0;
            self.r += 1;
            self.scroll();
        }
        let w = w.max(1);
        let idx = self.r * self.width + self.c;
        self.syms[idx] = sym.to_string();
        self.cells[idx] = sym.chars().next().unwrap_or(' ');
        for k in 1..w {
            if self.c + k < self.width {
                self.cells[self.r * self.width + self.c + k] = CONT;
                self.syms[self.r * self.width + self.c + k] = String::new();
            }
        }
        self.c += w;
        if self.c >= self.width {
            self.c = self.width - 1;
            self.wrap_pending = true;
        }
    }

    /// A zero-width mark with no pending base: real terminals attach it to the
    /// glyph before the cursor (this is exactly how the stray keycap box lands
    /// on a neighbouring character).
    fn combine_prev(&mut self, mark: &str) {
        if self.c > 0 {
            let idx = self.r * self.width + self.c - 1;
            self.syms[idx].push_str(mark);
        } else {
            // No previous glyph: the mark shows standalone at the cursor.
            let idx = self.r * self.width + self.c;
            self.syms[idx].push_str(mark);
        }
    }

    fn flush_pending(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let w = UnicodeWidthStr::width(self.pending.as_str());
        let sym = std::mem::take(&mut self.pending);
        self.put(&sym, w);
    }

    fn control(&mut self, ch: char) {
        match ch {
            '\r' => {
                self.flush_pending();
                self.c = 0;
                self.wrap_pending = false;
            }
            '\n' => {
                self.flush_pending();
                self.r += 1;
                self.wrap_pending = false;
                self.scroll();
            }
            c if (c as u32) < 0x20 => {
                self.flush_pending();
            }
            c => {
                let mut b = [0u8; 4];
                let s = c.encode_utf8(&mut b);
                let w = UnicodeWidthStr::width(s);
                if w == 0 {
                    if self.pending.is_empty() {
                        self.combine_prev(s);
                    } else {
                        self.pending.push_str(s);
                    }
                } else {
                    // A fresh base char closes the previous cluster: flush it
                    // as one put, then open a new pending. (Accumulating base
                    // chars into one run makes a mid-run overwrite — a diff
                    // that repaints only a run's tail — read as a stale
                    // glyph; real terminals overwrite cell-by-cell.)
                    self.flush_pending();
                    self.pending.push_str(s);
                }
            }
        }
    }

    fn feed(&mut self, data: &[u8]) {
        let text = String::from_utf8_lossy(data);
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch != '\x1b' {
                self.control(ch);
                continue;
            }
            self.flush_pending();
            match chars.peek() {
                Some('[') => {
                    chars.next();
                    let mut params = String::new();
                    let mut final_byte = None;
                    for n in chars.by_ref() {
                        let b = n as u32;
                        if (0x30..=0x3F).contains(&b) || (0x20..=0x2F).contains(&b) {
                            params.push(n);
                        } else if (0x40..=0x7E).contains(&b) {
                            final_byte = Some(n);
                            break;
                        } else {
                            break;
                        }
                    }
                    match final_byte {
                        Some('H') | Some('f') => {
                            let mut it = params.split(';');
                            let row: usize =
                                it.next().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                            let col: usize =
                                it.next().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                            self.r = (row - 1).min(self.height - 1);
                            self.c = (col - 1).min(self.width - 1);
                            self.wrap_pending = false;
                        }
                        Some('J') => {
                            let n = self.width * self.height;
                            self.cells = vec![' '; n];
                            self.syms = vec![String::new(); n];
                            self.wrap_pending = false;
                        }
                        Some('K') => {
                            for x in self.c..self.width {
                                self.cells[self.r * self.width + x] = ' ';
                                self.syms[self.r * self.width + x] = String::new();
                            }
                        }
                        _ => {}
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(n) = chars.next() {
                        if n == '\x07' {
                            break;
                        }
                        if n == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
        }
        self.flush_pending();
    }

    /// Row text with continuation cells collapsed (mirrors `buffer_to_text`).
    fn text(&self) -> Vec<String> {
        (0..self.height)
            .map(|y| {
                let mut out = String::new();
                for x in 0..self.width {
                    let idx = y * self.width + x;
                    if self.cells[idx] != CONT {
                        if self.syms[idx].is_empty() {
                            // A cell the terminal never received a write for
                            // still shows its initial content — a space. The
                            // diff skips unchanged blank cells (prev " " ==
                            // next " "), so without this the grid drops every
                            // space the product painted.
                            out.push(self.cells[idx]);
                        } else {
                            out.push_str(&self.syms[idx]);
                        }
                    }
                }
                out.trim_end().to_string()
            })
            .collect()
    }
}

/// The expected text of a rendered buffer (mirrors `render::buffer_to_text`).
fn buffer_text(buf: &Buffer) -> Vec<String> {
    let area = buf.area;
    let cells = buf.content();
    let width = area.width as usize;
    (0..area.height as usize)
        .map(|y| {
            let mut line = String::new();
            let mut x = 0;
            while x < width {
                let sym = cells[y * width + x].symbol();
                line.push_str(sym);
                x += UnicodeWidthStr::width(sym).max(1);
            }
            line.trim_end().to_string()
        })
        .collect()
}

fn text_delta(text: &str) -> TuiEvent {
    TuiEvent::Runtime(RuntimeEvent::TextDelta {
        session_id: SessionId::new(1),
        text: text.to_string(),
        agent_id: None,
        trace_id: None,
    })
}

/// The grid must model cell-by-cell overwrite: a diff that repaints only the
/// tail of a previously drawn run replaces those cells (real terminals
/// overwrite cell-by-cell), it does not leave the old glyphs beside the new.
/// A combining mark arriving in a later write still joins its base.
#[test]
fn grid_overwrites_a_run_tail_without_stale_glyphs() {
    let mut grid = Grid::new(10, 2);
    grid.feed("┌─┐".as_bytes());
    assert_eq!(grid.text()[0], "┌─┐");
    // Repaint only the middle cell of the run.
    grid.feed(b"\x1b[1;2H-");
    assert_eq!(grid.text()[0], "┌-┐");
    // A mark across writes combines with the base before the cursor.
    grid.feed(b"\x1b[1;4H1");
    grid.feed("\u{FE0F}\u{20E3}".as_bytes());
    assert!(
        grid.text()[0].contains("1\u{FE0F}\u{20E3}"),
        "mark did not combine with its base: {:?}",
        grid.text()[0]
    );
}

/// Drive the real app through the streaming events, emitting each frame's
/// diff exactly as the live loop does, and compare the replayed terminal grid
/// against the buffer after every frame. Returns human-readable mismatches.
fn drive(events: Vec<TuiEvent>) -> Vec<String> {
    let backend = TestBackend::new(W, H);
    let mut terminal = Terminal::new(backend).expect("terminal");
    let mut grid = Grid::new(W, H);
    let mut sink: Vec<u8> = Vec::new();
    let mut prev: Option<Buffer> = None;
    let mut failures = Vec::new();
    let mut app = App::new();

    for (i, ev) in events.into_iter().enumerate() {
        app.handle_event(ev);
        terminal.draw(|f| render::draw(f, &mut app)).expect("draw");
        let current = terminal.backend().buffer().clone();

        sink.clear();
        {
            let mut writer = CrosstermBackend::new(&mut sink);
            match &prev {
                None => {
                    // First frame: emit every cell, like a post-clear repaint.
                    let blank = Buffer::empty(current.area);
                    Backend::draw(&mut writer, blank.diff(&current).into_iter()).expect("emit");
                }
                Some(p) => {
                    Backend::draw(&mut writer, p.diff(&current).into_iter()).expect("emit");
                }
            }
        }
        grid.feed(&sink);

        let expected = buffer_text(&current);
        let got = grid.text();
        if got != expected {
            for (row, (g, e)) in got.iter().zip(expected.iter()).enumerate() {
                if g != e {
                    failures.push(format!(
                        "frame {i} row {row}:\n   grid: {g:?}\n   want: {e:?}"
                    ));
                }
            }
        }
        prev = Some(current);
    }
    failures
}

/// The live incident's chunk boundaries, verbatim: the keycap cluster of a
/// markdown heading arrives as `"…### 1"` | `"️"` | `"⃣ `docs…"` — and the
/// trailing wrap row keeps a bare `/` in cell 0 (the stray mark later attaches
/// to exactly this glyph in the incident screenshot).
#[test]
fn keycap_chunk_split_streaming_emission_is_faithful() {
    let chunks = [
        "案例素材定了：自研自用。方案已经完整，给你过目：\n\n## 📋 设计方案（三件交付物）\n\n### 1",
        "\u{FE0F}",
        "\u{20E3} `docs/ARCHITECTURE.md` 架构说明（中文，~200 行）\n\n> 语言选中文：与 `versioning-policy.md` 先例一致，G-Star 审核直接可读；后续需要再补英文版。\n\n**内容大纲**：\n- **分层总览（ASCII 分层图）：`phimint 产品壳`（config / TUI 接线 / 更新器 / banner / 系统提示词）→ `phi-agent 运行时`（编排 / 会话 / 流式 / 工具门面）→ `phi-kernel-tools`（文件 / shell / 上下文轮转）+ `code-intel`（LSP / repo map / ripgrep）→ `phi-tui` 组件库 + `agent-base` / `agent-works` 多 agent + `phi-telemetry` / `log-core` 可观测\n- **各 crate 职责边界**：一表说清「做什么、对外接口、依赖谁」，体现高内聚低耦合",
        "\n- **一条请求的数据流**：用户输入 → agent loop（模型流式）→ 工具调用（门面分发）→ 结果回注 → TUI 渲染\n\n### 2",
        "\u{FE0F}\u{20E3} `docs/CASES.md` 应用案例（中文，~120 行）\n\n不做：英文版架构文档（YAGNI）、案例不编造任何外部用户数据、官网大改。\n\n这样可以吗？",
    ];
    let mut events: Vec<TuiEvent> = chunks.iter().map(|c| text_delta(c)).collect();
    events.push(TuiEvent::TurnDone);

    let failures = drive(events);
    assert!(
        failures.is_empty(),
        "terminal grid diverged from the buffer (stale keycap-box glyphs / misplaced cells):\n{}",
        failures.join("\n")
    );
}

/// Same stream, but the second keycap cluster (`"### 2"` | `"️⃣"`) arrives
/// whole while the first is split — the two distinct chunk-boundary shapes.
#[test]
fn whole_keycap_chunk_emission_is_faithful() {
    let chunks = [
        "### 1",
        "\u{FE0F}\u{20E3} `docs/A.md` 说明\n\n- 项目：`x`（y / z）→ `w` 可观测",
        "\n\n### 2\u{FE0F}\u{20E3} 收尾",
    ];
    let mut events: Vec<TuiEvent> = chunks.iter().map(|c| text_delta(c)).collect();
    events.push(TuiEvent::TurnDone);

    let failures = drive(events);
    assert!(
        failures.is_empty(),
        "terminal grid diverged from the buffer:\n{}",
        failures.join("\n")
    );
}

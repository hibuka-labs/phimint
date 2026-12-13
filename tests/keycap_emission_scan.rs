//! Scan the REAL CrosstermBackend emission for stray keycap marks
//! (investigation, session 20261208_ae35ca5d). Drives the real app pipeline
//! with the session's exact chunks and records every byte the backend emits;
//! reports any print run containing a U+20E3 that is not preceded by U+FE0F
//! within the same run — the "empty keycap box" producer.

use phi_agent::{RuntimeEvent, SessionId};
use phi_agent_tui::app::{App, TuiEvent};
use phi_agent_tui::render;
use ratatui::Terminal;
use ratatui::TerminalOptions;
use ratatui::Viewport;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;

/// The height the scan renders at. The transcript is ~2.4 KB of chunks, which
/// at the narrowest scanned width (40) needs ~60 lines; 200 leaves room so
/// nothing is clipped away before the scan reads the bytes.
const SCAN_H: u16 = 200;

fn text_delta(text: &str) -> TuiEvent {
    TuiEvent::Runtime(RuntimeEvent::TextDelta {
        session_id: SessionId::new(1),
        text: text.to_string(),
        agent_id: None,
        trace_id: None,
    })
}

fn drive(w: u16, chunks: &[&str]) -> Vec<String> {
    use std::cell::RefCell;
    use std::io::Write;
    use std::rc::Rc;

    #[derive(Clone)]
    struct SharedSink(Rc<RefCell<Vec<u8>>>);
    impl Write for SharedSink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let sink = SharedSink(Rc::new(RefCell::new(Vec::new())));
    let backend = CrosstermBackend::new(sink.clone());
    // A FIXED viewport, not the default fullscreen one: `Terminal::new` asks
    // the ambient terminal for its size, and on a runner with no TTY that
    // query fails (crossterm falls back to `tput` and returns the stale
    // errno — EAGAIN / "Resource temporarily unavailable"). The scan reads
    // the bytes the backend emits, so the size it wants is the width under
    // test — never the width of whatever terminal the test happens to run in.
    let mut terminal = Terminal::with_options(
        backend,
        TerminalOptions {
            viewport: Viewport::Fixed(Rect::new(0, 0, w, SCAN_H)),
        },
    )
    .expect("terminal");
    let mut app = App::new();
    let mut findings = Vec::new();

    for (i, chunk) in chunks.iter().enumerate() {
        app.handle_event(text_delta(chunk));
        sink.0.borrow_mut().clear();
        terminal.draw(|f| render::draw(f, &mut app)).expect("draw");
        let bytes = String::from_utf8_lossy(&sink.0.borrow()).to_string();

        let mut run = String::new();
        let mut last_cup = String::new();
        let mut chars = bytes.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\u{1b}' {
                if !run.is_empty() {
                    check_run(&run, &last_cup, i, w, &mut findings);
                    run.clear();
                }
                if chars.peek() == Some(&'[') {
                    chars.next();
                    let mut params = String::new();
                    for n in chars.by_ref() {
                        if ('@'..='~').contains(&n) {
                            if n == 'H' {
                                last_cup = params.clone();
                            }
                            break;
                        }
                        params.push(n);
                    }
                } else {
                    while let Some(n) = chars.next() {
                        if n == '\u{7}' {
                            break;
                        }
                        if n == '\u{1b}' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                continue;
            }
            run.push(ch);
        }
        if !run.is_empty() {
            check_run(&run, &last_cup, i, w, &mut findings);
        }
    }
    findings
}

fn check_run(run: &str, cup: &str, frame: usize, w: u16, findings: &mut Vec<String>) {
    // A print run that STARTS with a VS16/keycap mark is a cluster torn from
    // its base by a cursor move: the terminal attaches the mark to whatever
    // glyph precedes the cursor and paints a keycap box around it (or an
    // empty box at a blank). Also flag any lone U+20E3 not directly after
    // U+FE0F within the run.
    if run.starts_with('\u{FE0F}') || run.starts_with('\u{20E3}') {
        findings.push(format!(
            "w={w} frame {frame} cup={cup}: run starts with orphan mark {run:?}"
        ));
    }
    for (j, _) in run.char_indices() {
        if run[j..].starts_with('\u{20E3}') {
            let prev = run[..j].chars().next_back();
            if prev != Some('\u{FE0F}') {
                findings.push(format!(
                    "w={w} frame {frame} cup={cup}: lone U+20E3 print run {run:?}"
                ));
            }
        }
    }
    // A run whose FE0F is not preceded by a base char in the same run is
    // also torn (base printed in an earlier run / different cell).
    for (j, _) in run.char_indices() {
        if run[j..].starts_with('\u{FE0F}') {
            let prev = run[..j].chars().next_back();
            match prev {
                None => {} // handled by the startswith check above
                Some('\u{FE0F}') | Some('\u{20E3}') => {
                    findings.push(format!(
                        "w={w} frame {frame} cup={cup}: doubled mark in run {run:?}"
                    ));
                }
                Some(_) => {}
            }
        }
    }
}

// The verbatim `text_delta` chunks of session 20261208_ae35ca5d.
include!("support/today_chunks.rs");

#[test]
fn scan_real_emission_for_stray_marks() {
    for w in [40u16, 48, 60, 80, 120, 211] {
        let findings = drive(w, TODAY);
        for f in &findings {
            eprintln!("{f}");
        }
        assert!(
            findings.is_empty(),
            "stray keycap marks found at w={w}: {}",
            findings.len()
        );
    }
}

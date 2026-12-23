//! Copy round-trip — incident 20261209_5cc2e789.
//!
//! What the transcript shows is what the selection copy must return. In the
//! incident a pasted prompt came back mangled: every newline collapsed to
//! `\r` and a `[text](url)` markdown link deleted whole. These tests pin the
//! message -> render -> select -> copy round trip on a synthetic fixture of
//! the same shape (fenced block carrying a markdown link, over-long lines,
//! a CR-collapsed variant), plus the user-echo face: a long echo must not
//! lose its tail on the way to the visual map.

use crossterm::event::{KeyCode, KeyModifiers};
use phi_agent::{RuntimeEvent, SessionId};
use phi_agent_tui::app::{App, TuiEvent};
use phi_agent_tui::render;
use phi_tui::selection::CharPoint;
use ratatui::Terminal;
use ratatui::backend::TestBackend;

/// The link whose loss marks the mangle. Inside the fixture's fenced block,
/// so the renderer must carry it verbatim.
const LINK: &str = "[widget](https://example.com/packages/extra/x86_64/uutils/files/)";

/// A fenced block of the incident's shape: multi-paragraph prompt text with
/// a markdown link inside the fence and no double spaces (the echo rejoin
/// check treats every double space as a wrap seam).
const BLOCK_BODY: &str = "\
The fixture repository is at /fixture.

Constraints:
- Do NOT use the network: no `curl`, `wget`, `git fetch`, `git clone`, `git pull`, `git push`, package installs from remote, etc.
- Do NOT modify any test files.

<issue_description>
Completion broken for `cp`

After installing through [widget](https://example.com/packages/extra/x86_64/uutils/files/), the completion seems broken.

When I type `cp file <Tab>`, only the flags are suggested. This is not the case with `mv`, and I have not found it anywhere else either.

</issue_description>

Resolve the issue.

(Note: this fixture note is long but stays under the wrap width so its round trip is exact.)";

/// The reply as the model streams it: prose around one fenced block.
fn reply() -> String {
    format!("Here is the fixture reply.\n\n## Block\n\n```\n{BLOCK_BODY}\n```\n\nDone.")
}

/// The incident's CR collapse (what the paste sent): every newline becomes
/// a bare `\r`, so the message renders as one unbroken run.
fn cr_collapsed() -> String {
    BLOCK_BODY.replace('\n', "\r")
}

/// Drive one assistant reply through the real pipeline and return the app
/// after a draw (the visual map — the copy's source — is a render product).
fn app_with_reply(width: u16, height: u16) -> App {
    let mut app = App::new();
    app.handle_event(TuiEvent::Runtime(RuntimeEvent::TextDelta {
        session_id: SessionId::new(1),
        text: reply(),
        agent_id: None,
        trace_id: None,
    }));
    app.handle_event(TuiEvent::TurnDone);
    draw(&mut app, width, height);
    app
}

fn draw(app: &mut App, width: u16, height: u16) {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
    terminal.draw(|f| render::draw(f, app)).expect("draw");
}

/// Select every visual row and return what a copy would put on the clipboard.
fn copy_all(app: &mut App) -> String {
    app.selection_state.select_range(
        CharPoint { row: 0, col: 0 },
        CharPoint {
            row: usize::MAX,
            col: usize::MAX,
        },
    );
    let text = app.selection_text();
    app.clear_selection();
    text
}

/// protects: a selection copy keeps a markdown link inside a fenced block
/// verbatim (incident: the pasted prompt lost `[text](url)` whole — 78
/// bytes gone). fails_when: the copy drops the link text, the URL, or both.
#[test]
fn selection_copy_keeps_the_markdown_link() {
    let mut app = app_with_reply(220, 60);
    let copied = copy_all(&mut app);
    assert!(
        copied.contains(LINK),
        "the copy ate the link:\ncopied: {copied:?}"
    );
}

/// protects: hard breaks join back as `\n`, never as a bare CR (incident:
/// every newline came back as `\r` and the message rendered as one run).
/// fails_when: the copied text contains a single `\r`.
#[test]
fn selection_copy_never_turns_newlines_into_cr() {
    let mut app = app_with_reply(220, 60);
    let copied = copy_all(&mut app);
    assert!(
        !copied.contains('\r'),
        "the copy turned newlines into CRs:\ncopied: {copied:?}"
    );
}

/// protects: the copy is a content-complete round trip — every non-empty
/// line of the fenced block comes back verbatim (gutter rows and wrap seams
/// may differ; the words may not). fails_when: any block line is missing.
#[test]
fn selection_copy_roundtrips_every_code_block_line() {
    let mut app = app_with_reply(220, 60);
    let copied = copy_all(&mut app);
    for line in BLOCK_BODY.lines().filter(|l| !l.trim().is_empty()) {
        assert!(
            copied.contains(line),
            "block line missing from the copy: {line:?}\ncopied: {copied:?}"
        );
    }
}

/// protects: a long user echo keeps its whole body on the map (incident: the
/// echo bubble showed only the first paragraph of a 757-char message — 214
/// chars — while the engine received the whole thing). Wide width so the
/// echo never wraps.
///
/// A CR-separated paste is normalized at the text-intake boundary (phi-tui
/// `wrap::normalize_newlines`: CR/CRLF are line breaks everywhere else — the
/// macOS clipboard hands out CR paragraphs — but every row splitter here cuts
/// on LF only, so an un-normalized paste lands glued into one block and its
/// paragraph structure is invisible at paint). So the echo carries the
/// message with its paragraphs intact, one row each — which means the fixture
/// is now 17 rows, past the 12-row fold threshold: a long echo collapses to
/// head + marker + tail until Ctrl+O expands it. The map is read expanded,
/// because that is the state the copy has to round-trip whole.
///
/// fails_when: `copy_all` of the echo rows differs from the submitted text.
#[test]
fn user_echo_keeps_the_whole_message() {
    let mangled = cr_collapsed();
    let mut app = App::new();
    app.push_user(&mangled);
    // Ctrl+O: the same switch that expands thinking unfolds long input.
    app.handle_key(KeyCode::Char('o'), KeyModifiers::CONTROL);
    draw(&mut app, 2000, 60);
    let copied = copy_all(&mut app);
    // The echo re-renders the message with the transcript's user prefix:
    // "> " on the first row, "  " on the continuation rows.
    let expected = mangled
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .enumerate()
        .map(|(i, line)| {
            if i == 0 {
                format!("> {line}")
            } else {
                format!("  {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(copied, expected, "the echo lost part of the message");
}

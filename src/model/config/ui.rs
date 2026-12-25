//! `ui.*` configuration: the completion popup band, the exit transcript
//! replay, and the resume replay budget. Split out of `config.rs` to respect
//! the 1000-line file rule (same layout as `config/tests.rs`).

use serde::Deserialize;

use phi_tui::popup_list::{PopupStyle, WidthSpec};

use super::{ConfigError, TipsConfig};

/// UI configuration: the completion popup band, the tips line, and the exit
/// transcript replay.
#[derive(Debug, Clone, Deserialize)]
pub struct UiConfig {
    #[serde(default)]
    pub popup: PopupConfig,
    #[serde(default)]
    pub tips: TipsConfig,
    /// What the restored terminal keeps when phimint exits.
    #[serde(default)]
    pub exit_dump: ExitDumpMode,
    /// `ui.resume_replay_limit` — how many messages the resume replay keeps
    /// at EACH end (head + tail; the hidden middle stands behind one quiet
    /// marker row). `0` = replay everything.
    #[serde(default = "default_resume_replay_limit")]
    pub resume_replay_limit: usize,
    /// How a copy reaches the clipboard when the machine has no local one
    /// (headless box, SSH session).
    #[serde(default)]
    pub osc52: Osc52Mode,
}

/// The resume replay's default per-end message budget: 256 head + 256 tail.
fn default_resume_replay_limit() -> usize {
    256
}

/// Hand-written so the replay budget takes its real default (a derived one
/// would leave a `usize` at 0 — which the knob reads as "replay everything").
impl Default for UiConfig {
    fn default() -> Self {
        Self {
            popup: PopupConfig::default(),
            tips: TipsConfig::default(),
            exit_dump: ExitDumpMode::default(),
            resume_replay_limit: default_resume_replay_limit(),
            osc52: Osc52Mode::default(),
        }
    }
}

/// `ui.osc52` — the terminal-clipboard fallback for copy.
///
/// `auto` (default) tries the local clipboard and falls back to the
/// terminal's own clipboard (OSC 52) only when there is no local one. `on`
/// always uses the terminal's; `off` never does. Some terminals disable
/// OSC 52 — `off` is the way out.
pub use phi_agent_tui::Osc52Mode;

/// `ui.exit_dump` — what the restored terminal shows after phimint quits.
///
/// phimint draws on the alternate screen, whose content the terminal discards
/// on exit, so "keep the record" is a replay printed to the primary screen
/// (see `phi_agent_tui::exit_dump`). The mode is the replay's completeness —
/// its vocabulary is the shell's; the config parsing that feeds it is product.
pub use phi_agent_tui::ExitDumpMode;

/// `ui.popup` — the `@`/`/` popup band. Missing fields take the widget defaults.
#[derive(Debug, Clone, Deserialize)]
pub struct PopupConfig {
    /// Draw a rounded border around the band.
    #[serde(default)]
    pub frame: bool,
    /// `"fill"` (match the composer width) or a column count.
    #[serde(default)]
    pub width: WidthConfig,
    /// Maximum rows shown.
    #[serde(default = "default_popup_height")]
    pub height: u16,
    /// Draw the dim rule under the rows.
    #[serde(default = "default_true")]
    pub separator: bool,
}

fn default_popup_height() -> u16 {
    PopupStyle::default().height
}

pub(super) fn default_true() -> bool {
    true
}

impl Default for PopupConfig {
    fn default() -> Self {
        Self {
            frame: false,
            width: WidthConfig::default(),
            height: default_popup_height(),
            separator: true,
        }
    }
}

/// `"fill"` or a column count.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum WidthConfig {
    Fill(String),
    Fixed(u16),
}

impl Default for WidthConfig {
    fn default() -> Self {
        Self::Fill("fill".to_string())
    }
}

impl PopupConfig {
    /// Convert to the widget style, validating `width` and `height`.
    pub fn to_style(&self) -> Result<PopupStyle, ConfigError> {
        let width = match &self.width {
            WidthConfig::Fixed(n) => WidthSpec::Fixed(*n),
            WidthConfig::Fill(s) if s == "fill" => WidthSpec::Fill,
            WidthConfig::Fill(other) => {
                return Err(ConfigError::ParseError(format!(
                    "ui.popup.width must be \"fill\" or a column count, got {other:?}"
                )));
            }
        };
        // Reject rather than clamp, matching `width` above: `height: 0` means
        // "show no rows", which leaves the band as bare chrome (an empty border
        // box when `frame` is on). Silently reinterpreting it hides the mistake;
        // the widget floors its content at one row anyway, so this only makes
        // the config surface honest.
        if self.height == 0 {
            return Err(ConfigError::ParseError(
                "ui.popup.height must be at least 1, got 0".to_string(),
            ));
        }
        Ok(PopupStyle {
            frame: self.frame,
            width,
            height: self.height,
            separator: self.separator,
            ..PopupStyle::default()
        })
    }
}

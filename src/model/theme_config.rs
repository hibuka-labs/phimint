//! `theme` — user color overrides over the built-in palette (config.json).
//!
//! Any subset of the palette's role names as `#rrggbb` strings:
//!
//! ```json
//! { "theme": { "user": "#98D8DB", "code": "#C3C9FF" } }
//! ```
//!
//! A missing key keeps the built-in value — and so does a value that is not
//! a parseable `#rrggbb`: a typo must never cost the TUI its colors (or the
//! process its startup).

use std::path::Path;

use phi_agent_tui::Theme;
use ratatui::style::Color;
use serde::Deserialize;

/// The `theme` section of config.json — every key optional. Role names are
/// [`Theme`]'s field names; see that struct for what each role means.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ThemeConfig {
    /// Markdown accent (inline code, links, math, headings).
    pub code: Option<String>,
    /// Your own input in the transcript — the human voice mark.
    pub user: Option<String>,
    /// Secondary content text (tool arguments, result bodies).
    pub muted: Option<String>,
    /// Status-band chrome (idle word, tip, mode hint).
    pub hint: Option<String>,
    /// The bottom-right status slot (scroll position, upgrade hint).
    pub good: Option<String>,
    /// Chrome: borders, timestamps, markers.
    pub faint: Option<String>,
    /// Process text (thinking).
    pub thought: Option<String>,
    /// Brand warm: the mode badge.
    pub warm: Option<String>,
    /// Brand warm, light end: the live phase word.
    pub warm_bright: Option<String>,
    /// The ask/prompt box border.
    pub prompt_border: Option<String>,
    /// Foregrounds that must read on any background.
    pub strong: Option<String>,
    /// Selection highlight background.
    pub selection_bg: Option<String>,
    /// Selection highlight foreground.
    pub selection_fg: Option<String>,
    /// A dim foreground stepped to survive sitting on `selection_bg`.
    pub lifted: Option<String>,
    /// The turn-final failure marker.
    pub error: Option<String>,
}

impl ThemeConfig {
    /// Overlay the section on a base palette; unset or unparseable keys keep
    /// the base value.
    pub fn apply(&self, base: Theme) -> Theme {
        let pick = |over: &Option<String>, keep: Color| {
            over.as_deref().and_then(parse_hex).unwrap_or(keep)
        };
        Theme {
            code: pick(&self.code, base.code),
            user: pick(&self.user, base.user),
            muted: pick(&self.muted, base.muted),
            hint: pick(&self.hint, base.hint),
            good: pick(&self.good, base.good),
            faint: pick(&self.faint, base.faint),
            thought: pick(&self.thought, base.thought),
            warm: pick(&self.warm, base.warm),
            warm_bright: pick(&self.warm_bright, base.warm_bright),
            prompt_border: pick(&self.prompt_border, base.prompt_border),
            strong: pick(&self.strong, base.strong),
            selection_bg: pick(&self.selection_bg, base.selection_bg),
            selection_fg: pick(&self.selection_fg, base.selection_fg),
            lifted: pick(&self.lifted, base.lifted),
            error: pick(&self.error, base.error),
            // Syntax-token palette: the config section has no keys for it yet,
            // so it rides the base scheme (same "unset keeps the base" rule).
            syntax: base.syntax,
        }
    }
}

/// `#rrggbb` (leading `#` required) → truecolor. Anything else is `None`.
fn parse_hex(s: &str) -> Option<Color> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    // Byte pairs straight off the string — no bit-shift casts (the approval
    // ladder guard bans `as u8` in this repo's sources).
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some(Color::Rgb(byte(0)?, byte(2)?, byte(4)?))
}

/// Read the `theme` section out of config.json. Best-effort throughout: no
/// file, no section, or unparseable content is the built-in palette — the
/// model-config load upstream is the one that reports real config errors.
pub fn load(config_json: Option<&Path>) -> ThemeConfig {
    let Some(path) = config_json else {
        return ThemeConfig::default();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return ThemeConfig::default();
    };
    from_value(&serde_json::from_str::<serde_json::Value>(&text).unwrap_or_default())
}

/// The `theme` section of an already-parsed config.json. A file without the
/// section (or a whole-file parse miss) reads as `Value::Null` — the empty
/// section, i.e. the built-in palette.
fn from_value(root: &serde_json::Value) -> ThemeConfig {
    serde_json::from_value(
        root.get("theme")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
    )
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_override_lands_and_the_rest_stays() {
        let cfg: ThemeConfig =
            serde_json::from_str(r##"{"user": "#123456", "code": "#ABCDEF"}"##).unwrap();
        let theme = cfg.apply(Theme::dark());
        assert_eq!(theme.user, Color::Rgb(0x12, 0x34, 0x56));
        assert_eq!(theme.code, Color::Rgb(0xab, 0xcd, 0xef));
        // Untouched slots keep the built-in palette.
        assert_eq!(theme.warm, Theme::dark().warm);
    }

    #[test]
    fn a_typo_never_recolors_a_slot() {
        // Negative probe — the guard's teeth: every bad form falls back.
        for bad in ["#12345", "123456", "#gggggg", "#12345678", ""] {
            let cfg: ThemeConfig =
                serde_json::from_str(&format!(r#"{{"user": "{bad}"}}"#)).unwrap();
            let theme = cfg.apply(Theme::dark());
            assert_eq!(
                theme.user,
                Theme::dark().user,
                "{bad:?} must keep the built-in color"
            );
        }
    }

    #[test]
    fn an_empty_section_is_the_default_palette() {
        let theme = ThemeConfig::default().apply(Theme::dark());
        assert_eq!(theme.user, Theme::dark().user);
        assert_eq!(theme.code, Theme::dark().code);
    }

    #[test]
    fn the_section_is_read_out_of_config_json() {
        // The whole-file shape, as the loader sees it.
        let root: serde_json::Value =
            serde_json::from_str(r##"{"main": "m", "theme": {"user": "#123456"}}"##).unwrap();
        let theme = from_value(&root).apply(Theme::dark());
        assert_eq!(theme.user, Color::Rgb(0x12, 0x34, 0x56));
    }

    #[test]
    fn no_section_and_no_file_mean_the_default_palette() {
        let root: serde_json::Value = serde_json::from_str(r#"{"main": "m"}"#).unwrap();
        assert_eq!(from_value(&root).user, ThemeConfig::default().user);
        assert_eq!(load(None).user, ThemeConfig::default().user);
    }
}

//! The wrap-up nudge: "you have been working without saying anything".
//!
//! The mirror image of `DefaultGuardConfig::reasoning_only_nudge`, which fires
//! when the model thinks without acting. This one fires when the model acts
//! without talking: [`Middleware::on_post_llm`] sees the turn's `full_text`,
//! and a run of turns that produce none is a run the user is watching in
//! silence. Session 20261115_39c267a3 ran 45 of those and never reported.
//!
//! Three rules govern it, the same three the verify gate is built on.
//!
//! **1. The signal is the missing hand-off, not silence.** Turn count is the
//! wrong lever — `execution_max_turns` already owns that, and a real coding
//! task legitimately runs long. Silence is the wrong lever too, and today's
//! data says why: M3.1-Flash drip-feeds rather than going quiet. In session
//! `20261115_2fbff82e` (a 254-turn release run) its longest run of empty turns
//! was 17 — under this middleware's threshold, so the nudge never fired —
//! while the worst 25-turn stretch put 228 characters in front of the user in
//! total, and the run kept going. Talking is not the same as handing the work
//! over: what is wrong is running long *without handing anything back* — the
//! report, or what is still pending. `text_len == 0` stays the cheap proxy
//! for that — directly visible here, and needing no tool-result plumbing.
//!
//! **2. Nudge once per user message, then degrade.**
//! [`WrapUpNudgeConfig::window_turns`] is the threshold; after one nudge the
//! counter restarts rather than firing again mid-task. A second nag says the same
//! sentence twice and costs a turn the model could have spent reporting (the verify
//! gate's D1, `max_nudges = 1`).
//!
//! **3. The nudge is advice, not a block.** It names the way out — report, or
//! say what is still pending — instead of ordering a stop. An ordered stop
//! mid-investigation loses work; an advisory one costs nothing if ignored.
//!
//! `20` is measured, not picked: across 226 real Claude Code requests the
//! longest run of silent turns had median 19, 85% landed in 15–19, and exactly
//! one exceeded 20. On our own runaways it reaches 100. See
//! `notes/prompt-redesign-design.md` §14.2.

use std::sync::Mutex;

use async_trait::async_trait;
use phi_agent::{AgentResult, Middleware, PostLlmCtx, UserMessageCtx};

/// When and what the wrap-up nudge says. See the module docs for why each
/// field is what it is.
#[derive(Debug)]
pub struct WrapUpNudgeConfig {
    /// Consecutive turns with no reply text before the nudge fires. `20` is
    /// calibrated against healthy behaviour, not guessed — see module docs.
    /// `0` is the off switch (a one-shot run spelled as a window).
    pub window_turns: usize,
    /// Whether the nudge exists at all: one-shot task mode (benchmark / CI /
    /// scripted) turns it off — a long silent stretch there is the agent
    /// working, not a user left hanging.
    pub enabled: bool,
    /// Self-identifying header so the nudge never reads as the user speaking
    /// (same shape as `VerifyGateConfig::nudge_header`).
    pub nudge_header: String,
    /// The advice. Must name the way out rather than order a stop.
    pub message: String,
}

impl Default for WrapUpNudgeConfig {
    fn default() -> Self {
        Self {
            window_turns: 20,
            enabled: true,
            nudge_header: "[wrap-up] This is not user input - it is a nudge.".to_string(),
            message: "You have not said anything to the user in a while. If you have \
                 enough to report, give a one-line progress note and keep going, or \
                 say what you are still waiting for."
                .to_string(),
        }
    }
}

/// How the outside spells the window: a turn count, or the off switch. The
/// wire vocabulary of both product surfaces — `--wrap-up-nudge` and
/// `config.json`'s `agent.wrap_up_nudge` — so the two can never drift into
/// different spellings of the same knob.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WrapUpWindow {
    Turns(usize),
    /// `0` and `off` both land here: the same silence.
    Off,
}

impl std::str::FromStr for WrapUpWindow {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("off") {
            return Ok(WrapUpWindow::Off);
        }
        match s.parse::<usize>() {
            Ok(0) => Ok(WrapUpWindow::Off),
            Ok(n) => Ok(WrapUpWindow::Turns(n)),
            Err(_) => Err(format!("expected a turn count or `off`, got `{s}`")),
        }
    }
}

/// `config.json` speaks the same two spellings as the CLI — a bare count
/// (`"wrap_up_nudge": 20`) or the word (`"wrap_up_nudge": "off"`). Numbers
/// can arrive float-shaped (JSON5 parsers), so all numeric visitors land in
/// one place; a garbage value is a named parse error, never a silent default.
impl<'de> serde::Deserialize<'de> for WrapUpWindow {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct WindowVisitor;

        impl serde::de::Visitor<'_> for WindowVisitor {
            type Value = WrapUpWindow;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a turn count or `off`")
            }

            fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                match v {
                    0 => Ok(WrapUpWindow::Off),
                    n => usize::try_from(n)
                        .map(WrapUpWindow::Turns)
                        .map_err(|_| E::custom(format!("window too large: {n}"))),
                }
            }

            fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                match u64::try_from(v) {
                    Ok(v) => self.visit_u64(v),
                    Err(_) => Err(E::custom(format!(
                        "expected a turn count or `off`, got `{v}`"
                    ))),
                }
            }

            fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                if v < 0.0 || v.fract() != 0.0 {
                    return Err(E::custom(format!(
                        "expected a turn count or `off`, got `{v}`"
                    )));
                }
                self.visit_u64(v as u64)
            }

            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                v.parse().map_err(E::custom)
            }
        }

        deserializer.deserialize_any(WindowVisitor)
    }
}

impl WrapUpNudgeConfig {
    /// The product's resolution order — the most specific signal wins: an
    /// explicit `--wrap-up-nudge` over `--autonomous`'s blanket off over
    /// the tool-face profile's `behavior.wrap_up_nudge` over
    /// `config.json`'s `agent.wrap_up_nudge` over the measured default
    /// (decision 6: CLI > profile > config.json). Message and header stay
    /// the framework's own copy — products pick when the nudge speaks, not
    /// what it says.
    pub fn resolve(
        wrap_up_nudge: Option<WrapUpWindow>,
        autonomous: bool,
        from_profile: Option<WrapUpWindow>,
        from_file: Option<WrapUpWindow>,
    ) -> Self {
        let window = wrap_up_nudge
            .or(if autonomous {
                Some(WrapUpWindow::Off)
            } else {
                None
            })
            .or(from_profile)
            .or(from_file);
        match window {
            Some(WrapUpWindow::Off) => Self {
                enabled: false,
                ..Self::default()
            },
            Some(WrapUpWindow::Turns(window_turns)) => Self {
                window_turns,
                ..Self::default()
            },
            None => Self::default(),
        }
    }
}

#[derive(Default)]
struct WrapUpState {
    /// Consecutive turns whose reply text was empty.
    silent_turns: usize,
    /// Nudges spent in the current user message.
    nudges: usize,
}

/// See the module docs.
pub struct WrapUpNudgeMiddleware {
    config: WrapUpNudgeConfig,
    state: Mutex<WrapUpState>,
}

impl WrapUpNudgeMiddleware {
    pub fn new(config: WrapUpNudgeConfig) -> Self {
        Self {
            config,
            state: Mutex::new(WrapUpState::default()),
        }
    }
}

#[async_trait]
impl Middleware for WrapUpNudgeMiddleware {
    /// One user message is one stretch of work and carries exactly one
    /// nudge budget (the verify gate's R1). Folding the counter here is what
    /// keeps a long task from being nagged once per silent stretch.
    async fn on_user_message(&self, _ctx: &mut UserMessageCtx) -> AgentResult<()> {
        let mut st = self.state.lock().expect("wrap-up state lock poisoned");
        st.silent_turns = 0;
        st.nudges = 0;
        Ok(())
    }

    async fn on_post_llm(&self, ctx: &mut PostLlmCtx) -> AgentResult<()> {
        // Off switches: a disabled nudge (one-shot task mode) or a zero window
        // neither counts nor injects — there is no silence it cares about.
        if !self.config.enabled || self.config.window_turns == 0 {
            return Ok(());
        }
        if !ctx.full_text.is_empty() {
            let mut st = self.state.lock().expect("wrap-up state lock poisoned");
            st.silent_turns = 0;
            return Ok(());
        }

        let nudge = {
            let mut st = self.state.lock().expect("wrap-up state lock poisoned");
            st.silent_turns += 1;
            if st.silent_turns >= self.config.window_turns && st.nudges == 0 {
                st.nudges += 1;
                st.silent_turns = 0;
                true
            } else {
                false
            }
        };
        if !nudge {
            return Ok(());
        }

        tracing::info!(
            session_id = ctx.session_id.id,
            turn = ctx.turn_count,
            window_turns = self.config.window_turns,
            "wrap-up nudge: no reply text for N turns in a row"
        );
        ctx.follow_up_message = Some(format!(
            "{} {}",
            self.config.nudge_header, self.config.message
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phi_agent::{Action, ActionFormat, FinishReason, ParseOutcome, SessionId};

    fn ctx(full_text: &str) -> PostLlmCtx {
        PostLlmCtx {
            session_id: SessionId::new(1),
            full_text: full_text.to_string(),
            parse: ParseOutcome::Empty,
            available_tools: vec![],
            turn_count: 1,
            total_actions: 0,
            nudge_count: 0,
            turn_actions: 0,
            skip_push: false,
            follow_up_message: None,
            finish_reason: FinishReason::Stop,
        }
    }

    fn silent_turn() -> PostLlmCtx {
        let mut c = ctx("");
        c.parse = ParseOutcome::Actions(vec![Action {
            id: "c1".to_string(),
            name: "read_file".to_string(),
            args: serde_json::json!({"path": "src/lib.rs"}),
            identity: String::new(),
            format: ActionFormat::ToolCall,
        }]);
        c
    }

    async fn run(mw: &WrapUpNudgeMiddleware, c: &mut PostLlmCtx) -> Option<String> {
        mw.on_post_llm(c).await.unwrap();
        c.follow_up_message.clone()
    }

    #[tokio::test]
    async fn a_nudge_arrives_after_the_threshold_of_silent_turns() {
        let mw = WrapUpNudgeMiddleware::new(WrapUpNudgeConfig {
            window_turns: 3,
            ..Default::default()
        });
        for i in 0..2 {
            assert!(run(&mw, &mut silent_turn()).await.is_none(), "turn {i}");
        }
        let msg = run(&mw, &mut silent_turn()).await;
        assert!(msg.is_some(), "the third silent turn must nudge");
    }

    #[tokio::test]
    async fn a_turn_that_speaks_resets_the_run() {
        let mw = WrapUpNudgeMiddleware::new(WrapUpNudgeConfig {
            window_turns: 3,
            ..Default::default()
        });
        run(&mw, &mut silent_turn()).await;
        run(&mw, &mut silent_turn()).await;
        // One word to the user, and the run starts over.
        assert!(run(&mw, &mut ctx("here is where I am.")).await.is_none());
        assert!(run(&mw, &mut silent_turn()).await.is_none());
        assert!(run(&mw, &mut silent_turn()).await.is_none());
        assert!(
            run(&mw, &mut silent_turn()).await.is_some(),
            "the counter must restart after the model speaks, not accumulate"
        );
    }

    #[tokio::test]
    async fn one_nudge_per_user_message() {
        // The verify gate's D1: a second nag says the same sentence twice and
        // costs a turn the model could have spent reporting.
        let mw = WrapUpNudgeMiddleware::new(WrapUpNudgeConfig {
            window_turns: 2,
            ..Default::default()
        });
        assert!(run(&mw, &mut silent_turn()).await.is_none());
        assert!(run(&mw, &mut silent_turn()).await.is_some());
        // Another silent stretch inside the same user message: no second nudge.
        for _ in 0..5 {
            assert!(run(&mw, &mut silent_turn()).await.is_none());
        }

        let mut uc = phi_agent::UserMessageCtx {
            session_id: SessionId::new(1),
            user_input: "next question".to_string(),
        };
        mw.on_user_message(&mut uc).await.unwrap();
        assert!(
            run(&mw, &mut silent_turn()).await.is_none()
                && run(&mw, &mut silent_turn()).await.is_some(),
            "a new user message must re-arm the budget"
        );
    }

    /// One-shot task mode (benchmark / CI / scripted): a long silent stretch
    /// is the agent working, not a user left hanging — the whole nudge must
    /// stay out of the way, and a `window_turns` of 0 is the same off switch.
    #[tokio::test]
    async fn a_disabled_or_zero_window_stays_quiet_for_thirty_silent_turns() {
        for (name, config) in [
            (
                "enabled: false",
                WrapUpNudgeConfig {
                    enabled: false,
                    ..Default::default()
                },
            ),
            (
                "window_turns: 0",
                WrapUpNudgeConfig {
                    window_turns: 0,
                    ..Default::default()
                },
            ),
        ] {
            let mw = WrapUpNudgeMiddleware::new(config);
            for i in 0..30 {
                assert!(
                    run(&mw, &mut silent_turn()).await.is_none(),
                    "{name}: turn {i} must not nudge"
                );
            }
        }
    }

    /// The explicit knob end to end: `window_turns: 3` fires on the third
    /// silent turn — never before — and still spends only one nudge per user
    /// message (module docs rule 2).
    #[tokio::test]
    async fn three_silent_turns_nudge_once_per_user_message() {
        let mw = WrapUpNudgeMiddleware::new(WrapUpNudgeConfig {
            window_turns: 3,
            ..Default::default()
        });
        assert!(run(&mw, &mut silent_turn()).await.is_none(), "turn 1");
        assert!(run(&mw, &mut silent_turn()).await.is_none(), "turn 2");
        assert!(run(&mw, &mut silent_turn()).await.is_some(), "turn 3");
        for i in 0..30 {
            assert!(
                run(&mw, &mut silent_turn()).await.is_none(),
                "no second nudge inside one user message (turn {i})"
            );
        }

        let mut uc = phi_agent::UserMessageCtx {
            session_id: SessionId::new(1),
            user_input: "next question".to_string(),
        };
        mw.on_user_message(&mut uc).await.unwrap();
        assert!(run(&mw, &mut silent_turn()).await.is_none());
        assert!(run(&mw, &mut silent_turn()).await.is_none());
        assert!(
            run(&mw, &mut silent_turn()).await.is_some(),
            "a new user message re-arms the same window"
        );
    }

    #[test]
    fn the_nudge_advises_and_marks_itself() {
        let c = WrapUpNudgeConfig::default();
        assert!(
            c.message.contains("report"),
            "the advice must name the way out: {0}",
            c.message
        );
        assert!(
            c.message.contains("or say what you are still waiting for"),
            "and offer the other exit, so an unfinished task is not forced to stop: {0}",
            c.message
        );
        assert!(
            !c.message.contains("Stop all tool calls"),
            "it must not order a stop — that is MaxTurnsNudge's job at the hard cap: {0}",
            c.message
        );
        assert!(
            c.nudge_header.contains("not user input"),
            "the header must keep the nudge from reading as the user: {0}",
            c.nudge_header
        );
    }

    #[test]
    fn the_default_threshold_is_the_measured_one() {
        // 226 real requests: median longest silent run 19, 85% in 15-19, one
        // over 20. Anything lower nags healthy behaviour.
        assert_eq!(WrapUpNudgeConfig::default().window_turns, 20);
    }

    /// The wire spelling both product surfaces speak (`--wrap-up-nudge` and
    /// `config.json`'s `agent.wrap_up_nudge`): a turn count, or the off
    /// switch — `0` and `off` are the same silence.
    #[test]
    fn window_spellings_parse_to_a_count_or_off() {
        assert_eq!("3".parse::<WrapUpWindow>().unwrap(), WrapUpWindow::Turns(3));
        assert_eq!("0".parse::<WrapUpWindow>().unwrap(), WrapUpWindow::Off);
        assert_eq!("off".parse::<WrapUpWindow>().unwrap(), WrapUpWindow::Off);
        assert_eq!("OFF".parse::<WrapUpWindow>().unwrap(), WrapUpWindow::Off);
        assert!("abc".parse::<WrapUpWindow>().is_err());
        assert!("-1".parse::<WrapUpWindow>().is_err());
    }

    /// The product's resolution order: an explicit `--wrap-up-nudge` is the
    /// most specific signal, then `--autonomous`'s blanket off, then the
    /// profile's `behavior.wrap_up_nudge`, then `config.json`'s
    /// `agent.wrap_up_nudge`, then the measured default (decision 6).
    #[test]
    fn the_product_resolution_orders_the_specific_signal_first() {
        // No signal anywhere: the measured default, on.
        let c = WrapUpNudgeConfig::resolve(None, false, None, None);
        assert!(c.enabled, "{c:?}");
        assert_eq!(c.window_turns, 20, "{c:?}");

        // The file sets the window.
        let c = WrapUpNudgeConfig::resolve(None, false, None, Some(WrapUpWindow::Turns(50)));
        assert!(c.enabled, "{c:?}");
        assert_eq!(c.window_turns, 50, "{c:?}");

        // The profile beats the file (face-lite: wrap-up off over any
        // config.json window).
        let c = WrapUpNudgeConfig::resolve(
            None,
            false,
            Some(WrapUpWindow::Off),
            Some(WrapUpWindow::Turns(50)),
        );
        assert!(!c.enabled, "profile over config.json: {c:?}");

        // One-shot mode silences the nudge even over a profile that wants
        // one.
        let c = WrapUpNudgeConfig::resolve(
            None,
            true,
            Some(WrapUpWindow::Turns(50)),
            Some(WrapUpWindow::Turns(50)),
        );
        assert!(!c.enabled, "{c:?}");

        // An explicit flag beats everything below it.
        let c = WrapUpNudgeConfig::resolve(Some(WrapUpWindow::Turns(3)), true, None, None);
        assert!(c.enabled, "{c:?}");
        assert_eq!(c.window_turns, 3, "{c:?}");

        // And `off` is the same silence spelled as a window.
        let c = WrapUpNudgeConfig::resolve(
            Some(WrapUpWindow::Off),
            true,
            Some(WrapUpWindow::Turns(50)),
            Some(WrapUpWindow::Turns(50)),
        );
        assert!(!c.enabled, "{c:?}");
    }

    /// Session 20261130_0c5a7101: the nudge fired mid-runaway and the agent
    /// answered it with more exploration — so the advice must demand the
    /// hand-off (the report), which `the_nudge_advises_and_marks_itself`
    /// pins. Session swe-ds-6690 taught the other half: the old copy ordered
    /// that report "never with new work", and an ordered stop mid-
    /// investigation loses work — the exact loss module docs rule 3 forbids.
    /// Demand the hand-off, never order the stop.
    #[test]
    fn the_default_message_never_orders_a_stop() {
        let c = WrapUpNudgeConfig::default();
        assert!(
            !c.message.contains("never with new work"),
            "an ordered stop mid-investigation loses work — no stop command in the advice: {0}",
            c.message
        );
    }
}

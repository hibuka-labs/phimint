//! `ask_user` — the text half of the design routing.
//!
//! A visual question goes to the design canvas (`canvas_push`); a conceptual
//! one — "do we do this at all", "which first", "which tech" — is a pick
//! between named candidates and gets a terminal picker instead of a prose
//! list. This tool only carries the question to the UI and waits for the
//! answer: the picker is `phi_agent_tui::picker`, and *when* to use the tool
//! is the design-canvas skill's call, not the tool's.
//!
//! The wait is human time, so the call pauses its execution clock
//! ([`ToolContext::pause_execution_clock`]) — the pipeline's tool budget must
//! not kill a question while the user is still reading it.

use std::sync::Arc;

use async_trait::async_trait;
use phi_agent::{AgentError, AgentResult, Content, Tool, ToolContext, ToolMetadata};
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

/// One candidate the user can pick, and what the user answered.
///
/// The vocabulary lives upstream (agent-types: the `ExecCtx` interaction
/// channel speaks the same shapes a cell's host-call ask does); this module
/// re-exports it so `crate::tools::ask_user` stays the phimint import path
/// for the UI. `id` is the model's stable key; `label` is what the picker
/// shows and what comes back as the answer.
pub use phi_agent::{AskAnswer, AskOption};

/// A question handed to the UI, carrying the channel the answer comes back on —
/// the shell's picker-queue vocabulary ([`phi_agent_tui::AskItem`]).
pub use phi_agent_tui::AskItem;

/// The `ask_user` tool: enqueue a question and wait on the oneshot.
pub struct AskUserTool {
    request_tx: mpsc::UnboundedSender<AskItem>,
}

/// Build the tool and the receiver the run loop services. Register the tool
/// root-only (like `canvas_*`) — a sub-agent must not open pickers of its own.
pub fn new_ask_user_tool() -> (Arc<AskUserTool>, mpsc::UnboundedReceiver<AskItem>) {
    let (request_tx, request_rx) = mpsc::unbounded_channel();
    (Arc::new(AskUserTool { request_tx }), request_rx)
}

impl AskUserTool {
    /// The picker queue sender, for the interaction channel (M3 T8): an ask
    /// from inside a code cell rides the same popup as the tool.
    pub fn ask_sender(&self) -> mpsc::UnboundedSender<AskItem> {
        self.request_tx.clone()
    }
}

#[async_trait]
impl Tool for AskUserTool {
    fn name(&self) -> &'static str {
        "ask_user"
    }

    fn description(&self) -> &'static str {
        "Use this tool only when you are blocked on a decision that is genuinely the user's to make: one you cannot resolve from the request, the code, or sensible defaults.\n\n\
         Usage notes:\n\
         - Users will always be able to select \"Other\" to provide custom text input.\n\
         - If you recommend a specific option, make that the first option in the list.\n\
         - The \"clarify\" exit is not picked: the user wants to clarify before answering: the question itself is wrong and the options are all guesses.\n\
         - A question the user skipped comes back as `skipped`. Treat that as \"do not ask this\" — never re-ask it in the same form.\n\n\
         Reserve this for decisions where the user's answer changes what you do next — not for choices with a conventional default or facts you can verify in the codebase yourself. In those cases pick the obvious option, mention it in your response, and proceed. A picker is for a decision that blocks you, **not for offering follow-up work** — do not ask \"want me to fix this too?\". When the question offers a change of direction or scope, one option must be to decline and keep going as we were: a picker whose every option advances the new frame is not a question.\n\n\
         The canvas is a surface for options and mockups the user clicks (`canvas_push`), not a place to put a question: a question on the canvas is a question the user has to hunt for.\n\n\
         The user may see only the question dialog: tool results and text you wrote earlier in this turn may not be on their screen while it is open. Make each question stand on its own: if it depends on something you found, say so briefly, and name the items you are asking about in the question itself."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "question": {
                    "type": "string",
                    "description": "The decision to make, in one line and the user's language."
                },
                "options": {
                    "type": "array",
                    "description": "The candidates: 2-4 of them.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "id": {
                                "type": "string",
                                "description": "Stable id ([A-Za-z0-9_-]), echoed back on pick."
                            },
                            "label": {
                                "type": "string",
                                "description": "Short label shown in the picker, in the user's language."
                            },
                            "note": {
                                "type": "string",
                                "description": "Optional one-line elaboration under the label."
                            }
                        },
                        "required": ["id", "label"]
                    }
                }
            },
            "required": ["question", "options"]
        })
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata {
            name: "ask_user".to_string(),
            description: "Concept-choice picker (text half of the design routing).".to_string(),
            origin: "phimint".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            requirements: vec![],
        }
    }

    async fn call(&self, args: &Value, ctx: &ToolContext) -> AgentResult<Vec<Content>> {
        let question = args
            .get("question")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if question.is_empty() {
            return Err(invalid("`question` is required and must be non-empty"));
        }
        let options = parse_options(args)?;

        let (answer_tx, answer_rx) = oneshot::channel();
        // Human time does not count against the tool budget.
        let _pause = ctx.pause_execution_clock();
        if self
            .request_tx
            .send(AskItem {
                question: question.to_string(),
                options,
                answer_tx,
            })
            .is_err()
        {
            // No UI attached (a detached run loop) — say so rather than hang.
            return Ok(vec![Content::text(
                "skipped: no terminal picker is attached to this session",
            )]);
        }

        tokio::select! {
            _ = ctx.cancel_token.cancelled() => Ok(vec![Content::text(
                "cancelled: the turn was stopped before the user answered",
            )]),
            answer = answer_rx => Ok(vec![Content::text(match answer {
                Ok(AskAnswer::Picked { id, label }) => format!("picked: {label} (id: {id})"),
                Ok(AskAnswer::Skipped) => "skipped: the user did not pick".to_string(),
                // The "Chat about this" pseudo-row: no pick was made, and the
                // user's question comes first — answer it in the reply.
                Ok(AskAnswer::Clarify { text }) => format!(
                    "not picked: the user wants to clarify before answering:\n{text}"
                ),
                // The prompt was dropped — by a cancelled turn (the run loop
                // drains them) or by a UI that went away. Say which.
                Err(_) if ctx.cancel_token.is_cancelled() => {
                    "cancelled: the turn was stopped before the user answered".to_string()
                }
                Err(_) => "skipped: the picker closed without an answer".to_string(),
            })]),
        }
    }
}

fn invalid(raw: &str) -> AgentError {
    AgentError::ToolArgsInvalid {
        name: "ask_user".to_string(),
        raw: raw.to_string(),
    }
}

fn parse_options(args: &Value) -> AgentResult<Vec<AskOption>> {
    let Some(items) = args.get("options").and_then(Value::as_array) else {
        return Err(invalid("`options` must be an array"));
    };
    if items.len() < 2 {
        return Err(invalid("`options` needs at least two candidates"));
    }
    let mut options = Vec::with_capacity(items.len());
    for item in items {
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        let label = item
            .get("label")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if id.is_empty() || label.is_empty() {
            return Err(invalid("every option needs a non-empty `id` and `label`"));
        }
        if options.iter().any(|o: &AskOption| o.id == id) {
            return Err(invalid("option `id`s must be unique"));
        }
        options.push(AskOption {
            id: id.to_string(),
            label: label.to_string(),
            note: item
                .get("note")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_string),
        });
    }
    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tool() -> (Arc<AskUserTool>, mpsc::UnboundedReceiver<AskItem>) {
        new_ask_user_tool()
    }

    fn two_options() -> Value {
        json!({
            "question": "先做哪个？",
            "options": [
                {"id": "a", "label": "搜索", "note": "先打通找文件"},
                {"id": "b", "label": "登录"}
            ]
        })
    }

    fn text_of(out: &[Content]) -> String {
        out.iter()
            .map(|c| match c {
                Content::Text { text } => text.clone(),
                other => format!("{other:?}"),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[tokio::test]
    async fn a_pick_comes_back_as_the_users_label() {
        let (tool, mut rx) = tool();
        let args = two_options();

        let call = tokio::spawn({
            let tool = tool.clone();
            let args = args.clone();
            async move { tool.call(&args, &ToolContext::for_test()).await }
        });

        let item = rx.recv().await.expect("question reaches the UI");
        assert_eq!(item.question, "先做哪个？");
        assert_eq!(item.options.len(), 2);
        assert_eq!(item.options[0].note.as_deref(), Some("先打通找文件"));
        item.answer_tx
            .send(AskAnswer::Picked {
                id: "b".into(),
                label: "登录".into(),
            })
            .unwrap();

        let out = call.await.unwrap().unwrap();
        assert_eq!(text_of(&out), "picked: 登录 (id: b)");
    }

    #[tokio::test]
    async fn esc_is_an_answer_too() {
        let (tool, mut rx) = tool();
        let call = tokio::spawn({
            let tool = tool.clone();
            let args = two_options();
            async move { tool.call(&args, &ToolContext::for_test()).await }
        });

        let item = rx.recv().await.unwrap();
        item.answer_tx.send(AskAnswer::Skipped).unwrap();

        let out = call.await.unwrap().unwrap();
        assert_eq!(text_of(&out), "skipped: the user did not pick");
    }

    /// protects: the clarify payload shape — a "Chat about this" answer wraps
    /// the user's words verbatim under the "not picked … clarify" prefix, so
    /// the model never misreads a question as a pick.
    /// fails_when: the wrapper text drifts, or the user's text is trimmed,
    /// reflowed or dropped.
    /// no_claim: what the model does with the clarification (reply/steer) or
    /// the picker UI that produced it.
    #[tokio::test]
    async fn a_clarification_comes_back_wrapped_for_the_model() {
        let (tool, mut rx) = tool();
        let call = tokio::spawn({
            let tool = tool.clone();
            let args = two_options();
            async move { tool.call(&args, &ToolContext::for_test()).await }
        });

        let item = rx.recv().await.unwrap();
        item.answer_tx
            .send(AskAnswer::Clarify {
                text: "搜索先做的话，登录放第几周？".into(),
            })
            .unwrap();

        let out = call.await.unwrap().unwrap();
        assert_eq!(
            text_of(&out),
            "not picked: the user wants to clarify before answering:\n搜索先做的话，登录放第几周？"
        );
    }

    /// protects: the tool face teaches the model the third exit exists and
    /// what its payload looks like.
    /// fails_when: the description drops the clarify wording (the model would
    /// improvise on an unknown result shape).
    /// no_claim: the exact prose beyond those anchors, or the skip/pick arms.
    #[test]
    fn the_tool_face_tells_the_model_about_the_clarify_exit() {
        let (tool, _rx) = tool();
        let description = tool.description();
        assert!(description.contains("clarify"), "{description}");
        assert!(
            description.contains("not picked: the user wants to clarify before answering:"),
            "{description}"
        );
    }

    /// Value: protects=the picker is reserved for decisions that block the
    /// work; fails_when=the description drops that bar and the tool becomes a
    /// place to ask anything, including whether to start more work.
    /// why_new=the_tool_face_tells_the_model_about_the_clarify_exit covers the
    /// clarify arm only; seam=none.
    /// no_claim=the model actually obeys it (prompt-side wording only).
    #[test]
    fn the_tool_face_only_offers_itself_for_a_blocking_decision() {
        let (tool, _rx) = tool();
        let description = tool.description();
        assert!(
            description.contains("blocked"),
            "the face must name the bar: ask only when blocked on a decision              that is genuinely the user's. {description}"
        );
        assert!(
            description.contains("not for offering follow-up work"),
            "offering follow-up work must be named as a non-reason: {description}"
        );
    }

    #[tokio::test]
    async fn a_stopped_turn_does_not_wait_for_a_picker() {
        let (tool, mut rx) = tool();
        let ctx = ToolContext::for_test();
        let call = tokio::spawn({
            let tool = tool.clone();
            let args = two_options();
            async move { tool.call(&args, &ctx).await }
        });

        let item = rx.recv().await.unwrap();
        // The user never answers; the turn is cancelled instead.
        drop(item);
        let out = call.await.unwrap().unwrap();
        assert!(
            text_of(&out).contains("picker closed"),
            "a dropped prompt must still return: {}",
            text_of(&out)
        );
    }

    #[tokio::test]
    async fn cancelling_the_turn_returns_instead_of_hanging() {
        let (tool, mut rx) = tool();
        let ctx = ToolContext::for_test();
        let token = ctx.cancel_token.clone();
        let call = tokio::spawn({
            let tool = tool.clone();
            let args = two_options();
            async move { tool.call(&args, &ctx).await }
        });

        let _item = rx.recv().await.unwrap();
        token.cancel();
        let out = call.await.unwrap().unwrap();
        assert!(
            text_of(&out).contains("cancelled"),
            "a cancelled turn must release the tool: {}",
            text_of(&out)
        );
    }

    #[tokio::test]
    async fn a_lonely_option_is_not_a_choice() {
        let (tool, _rx) = tool();
        let args = json!({
            "question": "做不做？",
            "options": [{"id": "a", "label": "做"}]
        });
        let err = tool
            .call(&args, &ToolContext::for_test())
            .await
            .unwrap_err();
        assert!(
            format!("{err}").contains("at least two"),
            "expected a rejection, got {err}"
        );
    }

    #[tokio::test]
    async fn an_empty_question_is_not_a_choice() {
        let (tool, _rx) = tool();
        let args = json!({
            "question": "  ",
            "options": [{"id": "a", "label": "a"}, {"id": "b", "label": "b"}]
        });
        let err = tool
            .call(&args, &ToolContext::for_test())
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("question"), "got {err}");
    }

    #[tokio::test]
    async fn duplicate_ids_are_rejected() {
        let (tool, _rx) = tool();
        let args = json!({
            "question": "哪个？",
            "options": [{"id": "a", "label": "a"}, {"id": "a", "label": "b"}]
        });
        let err = tool
            .call(&args, &ToolContext::for_test())
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("unique"), "got {err}");
    }

    #[test]
    fn the_tool_face_tells_the_model_where_the_canvas_ends() {
        let (tool, _rx) = tool();
        let description = tool.description();
        assert!(description.contains("canvas_push"), "{description}");
        assert!(description.contains("skipped"), "{description}");
        assert!(description.contains("never re-ask"), "{description}");
        assert_eq!(tool.name(), "ask_user");
    }

    /// Session 20261130_0c5a7101: the "which direction" picker offered four
    /// options that all advanced the detour, the user's casual reply became a
    /// five-repo commit mandate, and "go back to what we were doing" was
    /// never on the table. A direction-change question must carry the exit.
    #[test]
    fn the_tool_face_requires_a_decline_exit() {
        let (tool, _rx) = tool();
        assert!(
            tool.description().contains("one option must be to decline"),
            "a direction-change picker must carry the exit back to the \
             original task"
        );
    }
}

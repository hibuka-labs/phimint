//! Offline scoring for the evals runner (A-domain minimal ruler).
//!
//! This is a *ruler, not a lab*: pure-rule scoring of a recorded session
//! against a task's terminal-state assertions, a tool-call budget, and the
//! forbidden-pattern table in `evals/rules.md`. No LLM judge, no ablation.
//!
//! Data source is the session directory's `messages.jsonl` (full tool
//! arguments + results; `session.log` carries no tool arguments and is kept
//! for human forensics only — see `evals/rules.md` for the caliber note).
//!
//! The runner (`evals/runner.py`) drives live sessions; everything here is
//! offline-testable against recorded fixtures under `evals/fixtures/cases/`.

pub mod calls;
pub mod checks;
pub mod rules;
pub mod score;

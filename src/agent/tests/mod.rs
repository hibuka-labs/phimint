//! Guards the wiring lesson from session 20260903_9255c25e: the prompt the
//! model actually sees is `prompt::SYSTEM_PROMPT`. An earlier fix edited a dead
//! duplicate (src/prompt/mod.rs) and never reached the model — the 65×
//! `ListAgents` polling loop in that session was the result. These assertions
//! fail if the fan-in semantics drift out of the live text.

mod child_spawn;
mod faces;
mod finishing;
mod instructions;
mod js_backend;
mod prompt;
mod prompt_style;
mod purpose;
mod support;
mod tool_face;
mod trigger_face;
mod ttfb;
mod wiring;

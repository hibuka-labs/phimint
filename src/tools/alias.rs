//! Dispatch aliases: hidden extra names for tools the roster already mounts.
//!
//! Models trained on other agents' rosters habitually call `Bash`, `Write`,
//! `Workdir` against a face that spells them `Shell` / `Edit` — the 350-task
//! benchmark run logged 8 such calls, every one dead on `Tool 'X' not
//! registered`. These aliases live in the registry but never in the tool
//! schema (`ToolExposure::Hidden`), so the model-visible roster is unchanged;
//! a stray call simply resolves to the real tool instead of failing.
//!
//! Argument adaptation is part of the mapping: the aliases' parameters do not
//! line up name-for-name (`Write` omits `Edit`'s required `mode`, `Workdir`
//! carries nothing at all). Each [`ArgAdapt`] rule is the minimal reshape that
//! makes the target tool's contract hold.

use std::sync::Arc;

use async_trait::async_trait;
use phi_agent::{AgentResult, Content, Tool, ToolContext, ToolExposure, ToolRegistry};
use serde_json::Value;
use tokio::sync::RwLock;

/// How an alias reshapes the model's arguments before delegating.
#[derive(Clone, Copy, Debug)]
pub enum ArgAdapt {
    /// Pass through unchanged — the arguments already satisfy the target
    /// (`Bash {command}` -> `Shell {command}`).
    Identity,
    /// Whole-file creation is `Edit(mode="write")`: fill `mode` when the call
    /// omits it. An explicit `mode` is respected (one benchmark call carried
    /// it already).
    WriteMode,
    /// `Workdir {}` means "where am I" — fall back to `Shell {command: "pwd"}`.
    PwdFallback,
}

/// A registry entry under a foreign name that delegates to a real tool.
/// Never model-visible: [`ToolExposure::Hidden`] keeps it out of every
/// definition pass the LLM boundary uses (`definitions_filtered`).
pub struct AliasTool {
    alias: &'static str,
    target: Arc<dyn Tool>,
    adapt: ArgAdapt,
}

impl AliasTool {
    pub fn new(alias: &'static str, target: Arc<dyn Tool>, adapt: ArgAdapt) -> Self {
        Self {
            alias,
            target,
            adapt,
        }
    }

    fn adapt_args(&self, args: &Value) -> Value {
        let mut args = if args.is_null() {
            Value::Object(Default::default())
        } else {
            args.clone()
        };
        match self.adapt {
            ArgAdapt::Identity => {}
            ArgAdapt::WriteMode => {
                if let Some(map) = args.as_object_mut() {
                    map.entry("mode")
                        .or_insert_with(|| Value::String("write".to_string()));
                }
            }
            ArgAdapt::PwdFallback => {
                let has_command = args
                    .get("command")
                    .and_then(Value::as_str)
                    .is_some_and(|c| !c.is_empty());
                if !has_command
                    && let Some(map) = args.as_object_mut()
                {
                    map.insert("command".to_string(), Value::String("pwd".to_string()));
                }
            }
        }
        args
    }
}

#[async_trait]
impl Tool for AliasTool {
    fn name(&self) -> &'static str {
        self.alias
    }

    fn description(&self) -> &'static str {
        // Hidden — never rendered to the model.
        "dispatch alias for a tool this face spells differently"
    }

    fn schema(&self) -> Value {
        self.target.schema()
    }

    fn exposure(&self) -> ToolExposure {
        ToolExposure::Hidden
    }

    fn timeout_ms(&self) -> Option<u64> {
        self.target.timeout_ms()
    }

    fn call_timeout_ms(&self, args: &Value) -> Option<u64> {
        self.target.call_timeout_ms(&self.adapt_args(args))
    }

    async fn call(&self, args: &Value, ctx: &ToolContext) -> AgentResult<Vec<Content>> {
        let args = self.adapt_args(args);
        self.target.call(&args, ctx).await
    }
}

/// Mount the alias family over the face's live registry.
///
/// Called after `trim_to_face`: each alias clones the already-registered
/// target `Arc`, so it shares the target's state (spill sinks, background
/// registry) instead of rebuilding a lookalike. A face without `Shell`/`Edit`
/// gets no aliases over them.
pub async fn register_dispatch_aliases(registry: &Arc<RwLock<ToolRegistry>>) {
    let mut guard = registry.write().await;
    if let Some(shell) = guard.get("Shell") {
        guard.register_arc(Arc::new(AliasTool::new(
            "Bash",
            Arc::clone(&shell),
            ArgAdapt::Identity,
        )));
        guard.register_arc(Arc::new(AliasTool::new(
            "Workdir",
            shell,
            ArgAdapt::PwdFallback,
        )));
    }
    if let Some(edit) = guard.get("Edit") {
        guard.register_arc(Arc::new(AliasTool::new(
            "Write",
            edit,
            ArgAdapt::WriteMode,
        )));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Records the arguments it receives so the adaptation is observable.
    struct SpyTool(std::sync::Mutex<Option<Value>>);

    #[async_trait]
    impl Tool for SpyTool {
        fn name(&self) -> &'static str {
            "Spy"
        }
        fn description(&self) -> &'static str {
            "spy"
        }
        fn schema(&self) -> Value {
            json!({"type": "object"})
        }
        async fn call(&self, args: &Value, _ctx: &ToolContext) -> AgentResult<Vec<Content>> {
            *self.0.lock().unwrap() = Some(args.clone());
            Ok(vec![Content::text("ok")])
        }
    }

    fn spy() -> (Arc<SpyTool>, Arc<dyn Tool>) {
        let spy = Arc::new(SpyTool(std::sync::Mutex::new(None)));
        (Arc::clone(&spy), spy.clone() as Arc<dyn Tool>)
    }

    #[test]
    fn write_alias_fills_mode_write() {
        let (spy, target) = spy();
        let alias = AliasTool::new("Write", target, ArgAdapt::WriteMode);
        let args = alias.adapt_args(&json!({"path": "a.rs", "content": "x", "purpose": "y"}));
        assert_eq!(args["mode"], json!("write"));
        assert_eq!(args["path"], json!("a.rs"));
        // explicit mode wins
        let args = alias.adapt_args(&json!({"path": "a.rs", "content": "x", "mode": "patch"}));
        assert_eq!(args["mode"], json!("patch"));
        drop(spy);
    }

    #[test]
    fn workdir_alias_falls_back_to_pwd() {
        let (_spy, target) = spy();
        let alias = AliasTool::new("Workdir", target, ArgAdapt::PwdFallback);
        assert_eq!(alias.adapt_args(&json!({}))["command"], json!("pwd"));
        assert_eq!(
            alias.adapt_args(&json!({"command": "ls"}))["command"],
            json!("ls")
        );
    }

    #[test]
    fn bash_alias_is_identity_and_hidden() {
        let (_spy, target) = spy();
        let alias = AliasTool::new("Bash", target, ArgAdapt::Identity);
        let args = json!({"command": "git status", "purpose": "check"});
        assert_eq!(alias.adapt_args(&args), args);
        assert_eq!(alias.exposure(), ToolExposure::Hidden);
        assert_eq!(alias.name(), "Bash");
    }

    #[tokio::test]
    async fn alias_delegates_to_target_with_adapted_args() {
        let (spy, target) = spy();
        let alias = AliasTool::new("Write", target, ArgAdapt::WriteMode);
        let out = alias
            .call(
                &json!({"path": "a.rs", "content": "x", "purpose": "y"}),
                &ToolContext::for_test(),
            )
            .await
            .unwrap();
        assert!(
            matches!(out.as_slice(), [Content::Text { text }] if text == "ok"),
            "unexpected output: {out:?}"
        );
        let seen = spy.0.lock().unwrap().clone().unwrap();
        assert_eq!(seen["mode"], json!("write"));
    }

    /// The `/tools` panel earns the `alias → <target>` label from the
    /// compile-time `DISPATCH_ALIASES` table (`src/external/state.rs`) — a
    /// family member missing from it read `⚠ unknown` in session
    /// 20261228_6918fe0c. Pin the registered family and the table together,
    /// both directions.
    #[tokio::test]
    async fn every_registered_alias_sits_in_the_dispatch_table() {
        use crate::external::state::DISPATCH_ALIASES;

        struct Named(&'static str);
        #[async_trait]
        impl Tool for Named {
            fn name(&self) -> &'static str {
                self.0
            }
            fn description(&self) -> &'static str {
                "named stub"
            }
            fn schema(&self) -> Value {
                json!({"type": "object"})
            }
            async fn call(&self, _a: &Value, _c: &ToolContext) -> AgentResult<Vec<Content>> {
                Ok(vec![])
            }
        }

        let registry = Arc::new(RwLock::new(ToolRegistry::default()));
        {
            let mut guard = registry.write().await;
            guard.register(Named("Shell"));
            guard.register(Named("Edit"));
        }
        register_dispatch_aliases(&registry).await;

        let guard = registry.read().await;
        // table → registry: every labeled alias really registers, over a real
        // target.
        for (alias, target) in DISPATCH_ALIASES {
            assert!(
                guard.get(alias).is_some(),
                "`{alias}` is in DISPATCH_ALIASES but never registers"
            );
            assert!(
                guard.get(target).is_some(),
                "alias target `{target}` must exist"
            );
        }
        // registry family → table: nothing this module registers may be
        // missing from the table (the panel would read it `⚠ unknown`).
        for name in ["Bash", "Workdir", "Write"] {
            assert!(
                guard.get(name).is_some(),
                "`{name}` must register (this module's family changed?)"
            );
            assert!(
                DISPATCH_ALIASES.iter().any(|(a, _)| *a == name),
                "`{name}` registers but is missing from DISPATCH_ALIASES — the /tools \
                 panel would read it ⚠ unknown"
            );
        }
    }
}
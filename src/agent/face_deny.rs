//! Tool-face deny list — the batch-run seam (`agent.tool_face.deny`).
//!
//! Named for the SWE-testing harness first: a batch run has no human at the
//! picker, no memory worth keeping and no delegation budget, and every tool
//! on the wire is per-turn schema tax plus one more way to derail an
//! unattended run (the wrap-up-nudge incident of 2026-12-09 — a prompt-side
//! affordance talking an unattended run into stopping — is this same class).
//! The deny list takes names off the face: a denied tool is never mounted,
//! never named in the roster and never openable. Subtractive only — it can
//! never bring a withdrawn tool (`browser_*`, `canvas_*`) back.
//!
//! Enforcement is one purge plus two birth sites. [`FaceDeny::purge`] runs
//! after the build's late registrations — the framework-registered names
//! (`update_plan`, `view_image`, the `memory_*` and multi-agent families all
//! land inside `PhiAgent::build`) — and the two post-build registrations
//! consult [`FaceDeny::denies`] where the tool is born: `ask_user` at the
//! per-session boot in `shell::wire`, `tool_register` in `main`. Every prompt
//! reader (the roster, the purpose line, the sub-agent bullets) filters from
//! this same set: one list, every reader.
//!
//! An empty list is the shipped face: byte-identical prompt, and the wire
//! pin in `src/agent/tests/tool_face.rs` measuring it.
//!
//! Known limitation: a *trigger-bucket* tool's own description may still
//! name a denied tool (`notes_read` teaches "use `notes_write` with
//! `append: true`"). Those mount on events and their prose lives with the
//! tool impl — outside this seam. The always-on surfaces (system prompt,
//! roster, catalog, mounted schemas) are swept clean, and a model that
//! follows such a stale reference meets a clean gate error.

use std::collections::BTreeSet;
use std::sync::Arc;

use anyhow::{Result, bail};
use tokio::sync::RwLock;

use super::deferred;

/// Tool-face deny list. `Default` is the shipped face (nothing denied).
#[derive(Clone, Default, Debug)]
pub struct FaceDeny(BTreeSet<String>);

impl FaceDeny {
    /// Validate and build. Every name must be a known face member
    /// ([`deferred::known_tool_names`]) — a typo fails the config load
    /// instead of silently keeping a tool on the wire. Duplicates collapse.
    pub fn new(names: &[String]) -> Result<Self> {
        let mut set = BTreeSet::new();
        for raw in names {
            let name = raw.trim();
            if !deferred::known_tool_names().any(|known| known == name) {
                bail!(
                    "unknown tool name in `agent.tool_face.deny`: {name:?} \
                     (valid: {})",
                    deferred::known_tool_names().collect::<Vec<_>>().join(", ")
                );
            }
            set.insert(name.to_string());
        }
        Ok(Self(set))
    }

    /// Is this name denied?
    pub fn denies(&self, name: &str) -> bool {
        self.0.contains(name)
    }

    /// Nothing denied — the shipped face.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The memory block is one face: tools and the guidance template move
    /// together (the template teaches the family as a unit), so any denied
    /// `memory_*` turns the whole block off.
    pub fn memory_off(&self) -> bool {
        ["memory_write", "memory_list", "memory_delete"]
            .iter()
            .any(|n| self.denies(n))
    }

    /// The sub-agent family's prompt lines track its entry point: without
    /// `spawn_agent` there are no briefs and no reports to wait on.
    pub fn subagents_off(&self) -> bool {
        self.denies("spawn_agent")
    }

    /// The denied names this registry actually held (for the log line).
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(String::as_str)
    }

    /// Remove every denied name from the tool registry and from the shared
    /// openable-definition catalog `tool_search` reads. The post-build
    /// catch-all for the framework-registered names; the two later birth
    /// sites (`ask_user`, `tool_register`) consult [`Self::denies`] at
    /// registration instead.
    pub async fn purge(&self, registry: &Arc<RwLock<phi_agent::ToolRegistry>>) {
        if self.is_empty() {
            return;
        }
        let mut removed = Vec::new();
        {
            let mut guard = registry.write().await;
            for name in &self.0 {
                if guard.get(name).is_some() {
                    guard.remove(name);
                    removed.push(name.clone());
                }
            }
        }
        // A purged name must not survive in the catalog as an openable
        // candidate — the roster and the opener read from the same honesty:
        // denied means gone everywhere.
        {
            let catalog = registry.read().await.deferred_defs();
            let mut guard = catalog.write().expect("deferred-defs lock poisoned");
            for name in &self.0 {
                guard.remove(name);
            }
        }
        if !removed.is_empty() {
            tracing::info!(
                tools = %removed.join(", "),
                "tool-face deny: removed from the wire"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Value: protects=config typos against silent no-ops — a denied name
    /// that never existed keeps the real tool on the wire and the batch run
    /// pays for it later. fails_when=an unknown name parses. why_new=the
    /// deny seam is new. seam=config -> FaceDeny::new; no_claim=which names
    /// *should* be deniable.
    #[test]
    fn an_unknown_name_fails_the_load() {
        let err = FaceDeny::new(&["askuser".to_string()]).unwrap_err();
        assert!(
            err.to_string().contains("askuser"),
            "the error names the typo: {err}"
        );
    }

    #[test]
    fn known_names_parse_and_collapse() {
        let deny = FaceDeny::new(&[
            "ask_user".to_string(),
            "ask_user".to_string(),
            "  skill  ".to_string(),
        ])
        .unwrap();
        assert!(deny.denies("ask_user") && deny.denies("skill"));
        assert_eq!(deny.names().count(), 2, "duplicates collapse");
        assert!(!deny.is_empty());
    }

    #[test]
    fn memory_and_subagent_predicates_follow_their_entry_names() {
        let deny = FaceDeny::new(&["memory_list".to_string()]).unwrap();
        assert!(deny.memory_off(), "any memory_* turns the block off");
        assert!(!deny.subagents_off());

        let deny = FaceDeny::new(&["spawn_agent".to_string()]).unwrap();
        assert!(deny.subagents_off());
        assert!(!deny.memory_off());
    }

    #[test]
    fn the_default_face_denies_nothing() {
        let deny = FaceDeny::default();
        assert!(deny.is_empty() && !deny.denies("ask_user"));
    }

    /// Value: protects=config shape — `agent.tool_face.deny` from
    /// `config.json` is the seam's product side (the SWE harness writes it);
    /// absent must default to the shipped face. fails_when=the JSON shape
    /// stops parsing. why_new=the config field is new.
    #[test]
    fn tool_face_config_parses_from_json() {
        let cfg: crate::model::config::ToolFaceConfig =
            serde_json::from_str(r#"{"deny": ["ask_user", "skill"]}"#).unwrap();
        assert_eq!(cfg.deny, vec!["ask_user", "skill"]);
        let absent: crate::model::config::ToolFaceConfig = serde_json::from_str("{}").unwrap();
        assert!(absent.deny.is_empty(), "absent is the shipped face");
    }
}

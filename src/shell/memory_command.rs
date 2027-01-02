//! The memory maintenance face: `/memory` (health line) and `/memory gc`
//! (manual tidy-up — memory-design-v2 §4.2 触发③ / §8).
//!
//! Thin product layer, split out of [`crate::shell::commands`] the same way
//! as [`crate::shell::model_command`]: the framework owns the gc judgments,
//! snapshot and receipts (`MemoryStore::gc(true)`, `one_line_receipt_manual()`)
//! and the threshold verdict (`MemoryStore::threshold_state()`); this module
//! only calls them on the workspace store and (when configured) the
//! user-level store, and renders the health stats plus the §11 observability
//! counter tail (`gc_runs=… write_rejected=… search_hits=… demoted=…
//! revived=…`). Note that `gc(true)` also runs the aging sweep, demoting
//! stale memories into `cold/`. Counters are attributed by anchor: the `this` line's
//! `search_hits` / `revived` include sibling-workspace hits because sibling
//! stores share the workspace anchor's counters — totals are right, ownership
//! follows the anchor. Nothing here reaches into shell state.

use std::sync::Arc;

use phi_agent::{MemoryStore, Scenario, ThresholdState};

/// Handle the `/memory` family: bare `/memory` shows the health line,
/// `/memory gc` runs the explicit apply on every configured store and prints
/// the one-line receipt(s). Returns `None` when `input` is not a `/memory`
/// command.
pub(super) fn handle_memory_command(input: &str, scenario: &Arc<Scenario>) -> Option<String> {
    let input = input.trim();
    let rest = if input == "/memory" {
        ""
    } else {
        let args = input.strip_prefix("/memory")?;
        if !args.starts_with(char::is_whitespace) {
            return None;
        }
        args.trim()
    };

    match rest {
        "" => Some(health_report(scenario)),
        "gc" => Some(gc_report(scenario)),
        other => Some(format!(
            "usage: /memory [gc] — bare: memory health (index bytes, entries, threshold state); \
             gc: archive orphans/expired, trim fat hooks, and demote stale memories to cold/ \
             (explicit apply); got {other:?}"
        )),
    }
}

/// The configured stores in display order: this workspace first, then the
/// user-level (随身) store when configured.
fn stores(scenario: &Scenario) -> Vec<(&'static str, &Arc<MemoryStore>)> {
    let mut stores = vec![("this", &scenario.workspace)];
    if let Some(user) = &scenario.user {
        stores.push(("user", user));
    }
    stores
}

/// `/memory gc`: explicit apply (`gc(true)`) on every configured store — the
/// only path that trims fat hooks, and also the aging sweep (stale memories
/// move to `cold/`). One receipt line per store; a store error is reported in
/// its own line without aborting the other store.
fn gc_report(scenario: &Scenario) -> String {
    let mut lines = Vec::new();
    for (scope, store) in stores(scenario) {
        match store.gc(true) {
            Ok(report) => lines.push(format!("{scope}: {}", report.one_line_receipt_manual())),
            Err(e) => lines.push(format!("{scope}: memory gc failed: {e}")),
        }
    }
    lines.join("\n")
}

/// Bare `/memory`: the read-only health line per configured store (truth
/// projection bytes / configured limit / entry count / threshold state).
fn health_report(scenario: &Scenario) -> String {
    let mut lines = Vec::new();
    for (scope, store) in stores(scenario) {
        lines.push(health_line(scope, store));
    }
    lines.join("\n")
}

fn health_line(scope: &str, store: &MemoryStore) -> String {
    let entries = store.list_memories().len();
    let limits = store.limits();
    let tail = metrics_tail(store);
    let state = match store.threshold_state() {
        Ok(state) => state,
        Err(_) => {
            return format!(
                "memory health — {scope}: {entries} {}, index unreadable; {tail}",
                entry_word(entries)
            );
        }
    };
    let index_bytes = state.index_bytes();
    let state_text = match state {
        ThresholdState::Disabled { .. } => "disabled".to_string(),
        ThresholdState::InvalidThreshold { .. } => format!(
            "threshold {:?} out of 0.0..=1.0 — auto-gc disabled",
            limits.gc_auto_threshold
        ),
        ThresholdState::Under { .. } => format!(
            "under threshold ({:.0}% of {}B)",
            limits.gc_auto_threshold * 100.0,
            limits.index_max_bytes
        ),
        ThresholdState::Over { .. } => format!(
            "over threshold ({:.0}% of {}B) — startup auto-gc runs",
            limits.gc_auto_threshold * 100.0,
            limits.index_max_bytes
        ),
    };
    format!(
        "memory health — {scope}: {index_bytes}B / {}B limit, {entries} {}, {state_text}; {tail}",
        limits.index_max_bytes,
        entry_word(entries)
    )
}

/// The observability counter tail of a health line (memory-design-v2 §11):
/// read-only view of the store's shared counters — `/memory` is the product
/// surface, the same numbers ride `SessionMetrics.custom.memory`. The
/// workspace store's counters are the scenario anchor, so sibling-workspace
/// search hits/revives are attributed to `this` (totals right, by anchor).
fn metrics_tail(store: &MemoryStore) -> String {
    let m = store.metrics().snapshot();
    format!(
        "gc_runs={} write_rejected={} search_hits={} demoted={} revived={}",
        m.gc_runs, m.write_rejected, m.search_hits, m.demoted, m.revived
    )
}

/// `1 entry` vs `0/2 entries` (plural only when it is not one).
fn entry_word(entries: usize) -> &'static str {
    if entries == 1 { "entry" } else { "entries" }
}

#[cfg(test)]
mod tests;

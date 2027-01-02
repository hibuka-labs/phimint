//! Shared fixtures for integration tests that build the product command
//! table. Pure handle constructors — no disk I/O until a command runs.

use std::sync::Arc;

/// The `/memory` handle for `command_table` in cards that exercise other
/// command families (model pick / model pointer): a scenario backed by a
/// per-process temp path, untouched because those cards never dispatch a
/// memory command.
pub fn command_memory() -> Arc<phi_agent::Scenario> {
    Arc::new(phi_agent::Scenario {
        workspace: Arc::new(phi_agent::MemoryStore::new(
            std::env::temp_dir().join(format!(
                "phimint-cmd-table-test-memory-{}",
                std::process::id()
            )),
            "MEMORY.md",
        )),
        user: None,
        others: vec![],
    })
}

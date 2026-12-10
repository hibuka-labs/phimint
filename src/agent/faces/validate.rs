//! Startup validation for tool-face profiles (tool-face-profiles-design
//! 「启动校验」): every rule refuses to start, the same temper as the old
//! deny list's "typo fails startup" — a silently ignored misconfiguration
//! is a silently wrong tool face.

use anyhow::Result;

use super::{FaceProfile, KNOWN_TOOLS};

/// The five rules, checked in order:
/// 1. every name (buckets, trigger `tool`, `mount` targets) is a known
///    tool (a typo fails startup instead of ghosting a tool);
/// 2. the three buckets are disjoint and duplicate-free;
/// 3. every triggered tool is mounted by at least one trigger row —
///    otherwise it is unreachable (the 拔牙 for 方案 A's "easy to miss");
/// 4. a trigger row's `tool` is known and its `mount` targets sit in the
///    triggered bucket;
/// 5. shape legality (`when`/`on`) is enforced at parse time.
pub(super) fn check(source: &str, profile: &FaceProfile) -> Result<()> {
    // Rule 1 — known names everywhere a name can appear.
    for (i, name) in profile.resident().enumerate() {
        known(source, &format!("tools.resident[{i}]"), name)?;
    }
    for (i, entry) in profile.deferred().iter().enumerate() {
        known(source, &format!("tools.deferred[{i}].name"), &entry.name)?;
    }
    for (i, name) in profile.triggered().enumerate() {
        known(source, &format!("tools.triggered[{i}]"), name)?;
    }
    for (i, row) in profile.triggers().iter().enumerate() {
        if let super::TriggerRow::Tool { tool, .. } = row {
            known(source, &format!("triggers[{i}].tool"), tool)?;
        }
        for (j, name) in row.mounts().iter().enumerate() {
            known(source, &format!("triggers[{i}].mount[{j}]"), name)?;
        }
    }

    // Rule 2 — disjoint buckets, no duplicates.
    let mut seen: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for (i, name) in profile.resident().enumerate() {
        push_unique(&mut seen, source, &format!("tools.resident[{i}]"), name)?;
    }
    for (i, entry) in profile.deferred().iter().enumerate() {
        push_unique(
            &mut seen,
            source,
            &format!("tools.deferred[{i}].name"),
            &entry.name,
        )?;
    }
    for (i, name) in profile.triggered().enumerate() {
        push_unique(&mut seen, source, &format!("tools.triggered[{i}]"), name)?;
    }

    // Rule 3 — every triggered tool is reachable through some row.
    for (i, name) in profile.triggered().enumerate() {
        let covered = profile
            .triggers()
            .iter()
            .any(|row| row.mounts().iter().any(|m| m == name));
        if !covered {
            anyhow::bail!(
                "{source}: tools.triggered[{i}]: `{name}` is never mounted by any \
                 trigger row — unreachable on this face"
            );
        }
    }

    // Rule 4 — trigger rows point at known tools and into the bucket that
    // can actually be mounted mid-run.
    for (i, row) in profile.triggers().iter().enumerate() {
        for (j, name) in row.mounts().iter().enumerate() {
            if profile.bucket(name) != Some(super::Bucket::Triggered) {
                anyhow::bail!(
                    "{source}: triggers[{i}].mount[{j}]: `{name}` is not in the \
                     `triggered` bucket (mounting it would grow the face)"
                );
            }
        }
    }

    Ok(())
}

fn known(source: &str, path: &str, name: &str) -> Result<()> {
    if !KNOWN_TOOLS.contains(&name) {
        anyhow::bail!(
            "{source}: {path}: unknown tool name `{name}` (valid: {})",
            KNOWN_TOOLS.join(", ")
        );
    }
    Ok(())
}

fn push_unique(
    seen: &mut std::collections::HashMap<String, String>,
    source: &str,
    path: &str,
    name: &str,
) -> Result<()> {
    if let Some(prior) = seen.insert(name.to_string(), path.to_string()) {
        anyhow::bail!(
            "{source}: {path}: `{name}` already appears at `{prior}` — the three \
             buckets must not overlap or repeat"
        );
    }
    Ok(())
}

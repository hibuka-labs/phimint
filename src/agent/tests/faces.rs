//! Tool-face profile pins (tool-face-profiles-design 2026-12-10): the two
//! embedded faces' identity, the loader's name/path seam, and the startup
//! validation's negative probes. The mechanism consumers pin their own
//! bytes in `tool_face.rs` / `prompt.rs` / `deferred.rs`.

use serde_json::json;

use crate::agent::faces::{EventKind, FaceProfile, TriggerRow};

/// Value: protects=the shipped face's identity — face-default IS today's
/// 13/12/7 tables moved verbatim (2026-12-10 拍板：搬家不是重设计；规格的
/// 「14/12/7」是笔误，RESIDENT_TOOLS 实为 13). fails_when=any name,
/// capability or trigger mapping drifts. why_new=the profile is new.
/// seam=embedded JSON; no_claim=that this face is optimal.
#[test]
fn face_default_is_the_shipped_13_12_7_verbatim() {
    let face = FaceProfile::face_default();
    assert_eq!(face.name(), "face-default");
    let resident: Vec<&str> = face.resident().collect();
    assert_eq!(
        resident,
        vec![
            "tool_search",
            "ask_user",
            "skill",
            "update_plan",
            "read_file",
            "write_file",
            "edit_file",
            "list_files",
            "search",
            "execute_command",
            "code_cell",
            "spawn_agent",
            "repo_map",
        ],
        "13 resident tools, the former RESIDENT_TOOLS verbatim"
    );
    assert_eq!(
        face.deferred().len(),
        12,
        "the former DEFERRED_TOOLS verbatim"
    );
    assert_eq!(face.deferred()[0].name, "view_image");
    assert_eq!(face.deferred()[0].capability, "read a picture's contents");
    assert_eq!(face.deferred()[1].name, "send_message");
    assert_eq!(
        face.deferred()[1].capability,
        "delegate independent work to a sub-agent"
    );
    assert_eq!(face.deferred()[11].name, "web_fetch");
    assert_eq!(face.deferred()[11].capability, "fetch a web page as text");
    let triggered: Vec<&str> = face.triggered().collect();
    assert_eq!(
        triggered,
        vec![
            "verify",
            "diagnostics",
            "history",
            "notes_read",
            "write_handoff",
            "task_output",
            "task_input",
        ],
        "7 triggered tools, the former TRIGGERED_TOOLS verbatim"
    );
    // Trigger mappings verbatim — including the lsp_publish row (2026-12-10
    // 拍板：lsp_publish 行只进 face-default，保住 push 挂载 diagnostics 的
    // 现状行为).
    assert_eq!(face.triggers().len(), 6);
    assert_eq!(
        face.mounts_for_call("edit_file", &json!({})),
        vec!["verify", "diagnostics"]
    );
    assert_eq!(
        face.mounts_for_call("write_file", &json!({})),
        vec!["verify", "diagnostics"]
    );
    assert_eq!(
        face.mounts_for_call("code_cell", &json!({})),
        vec!["verify", "diagnostics"]
    );
    assert_eq!(
        face.mounts_for_call("execute_command", &json!({"command": "ls"})),
        Vec::<&str>::new(),
        "a plain command must not drag the task bucket in"
    );
    assert_eq!(
        face.mounts_for_call("execute_command", &json!({"command": "bash", "pty": true})),
        vec!["task_output", "task_input"]
    );
    assert_eq!(
        face.mounts_for_event(EventKind::WindowRotation),
        vec!["history", "notes_read", "write_handoff"]
    );
    assert_eq!(
        face.mounts_for_event(EventKind::LspPublish),
        vec!["diagnostics"]
    );
    assert!(
        face.behavior().wrap_up_nudge.is_none(),
        "face-default declares nothing — config.json keeps its say"
    );
}

/// Value: protects=the batch face — face-lite pins 8/0/7 + wrap-up nudge
/// off (the SWE 跑批 face, replacing the harness's `tool_face.deny` long
/// list). fails_when=buckets, triggers or behavior drift. why_new=the
/// profile is new. seam=embedded JSON.
#[test]
// 8 resident / 0 deferred / 6 triggered (was 7 — `diagnostics` went
// 2026-12-11: it is the only LSP-backed tool, and official SWE-bench
// containers ship no language servers, so a batch face that carries it
// teaches a tool the official environment cannot answer).
fn face_lite_is_the_8_0_6_batch_face() {
    let face = FaceProfile::face_lite();
    assert_eq!(face.name(), "face-lite");
    let resident: Vec<&str> = face.resident().collect();
    assert_eq!(
        resident,
        vec![
            "read_file",
            "write_file",
            "edit_file",
            "list_files",
            "search",
            "execute_command",
            "code_cell",
            "repo_map",
        ]
    );
    assert!(face.deferred().is_empty(), "0 named-only");
    assert_eq!(face.triggered().count(), 6);
    assert_eq!(
        face.behavior().wrap_up_nudge,
        Some(crate::agent::wrap_up::WrapUpWindow::Off),
        "an unattended run never gets the wrap-up nudge"
    );
    assert_eq!(face.triggers().len(), 5, "lite 不带 lsp_publish 行（拍板）");
    assert!(face.mounts_for_event(EventKind::LspPublish).is_empty());
    assert!(
        !face.opener_on(),
        "no tool_search — the trigger bucket waits for events"
    );
}

/// Value: protects=loader disambiguation — an embedded name loads from the
/// binary, anything else is a filesystem path with a named error.
/// fails_when=the seam silently swallows a typo'd profile name.
#[test]
fn the_loader_takes_an_embedded_name_or_a_path() {
    assert_eq!(
        FaceProfile::load("face-default").unwrap().name(),
        "face-default"
    );
    assert_eq!(FaceProfile::load("face-lite").unwrap().name(), "face-lite");

    let err = FaceProfile::load("face-nope").unwrap_err().to_string();
    assert!(err.contains("face-nope"), "the error names the miss: {err}");

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("custom.json");
    std::fs::write(&path, include_str!("../faces/face-lite.json")).unwrap();
    let loaded = FaceProfile::load(path.to_str().unwrap()).unwrap();
    assert_eq!(loaded.name(), "face-lite", "a file profile parses the same");

    let bad = tmp.path().join("bad.json");
    std::fs::write(&bad, "{not json").unwrap();
    let err = FaceProfile::load(bad.to_str().unwrap())
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("bad.json"),
        "the error carries the path: {err}"
    );

    let wrong = tmp.path().join("wrong.json");
    std::fs::write(&wrong, r#"{"name": "x", "tools": {"resident": 3}}"#).unwrap();
    let err = FaceProfile::load(wrong.to_str().unwrap())
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("wrong.json") && err.contains("tools.resident"),
        "{err}"
    );
}

/// A minimal valid profile as a JSON value — the negative probes mutate
/// one field each and demand a named startup error.
fn minimal() -> serde_json::Value {
    json!({
        "name": "t",
        "tools": {
            "resident": ["read_file"],
            "deferred": [{"name": "web_fetch", "capability": "fetch a web page as text"}],
            "triggered": ["verify"]
        },
        "triggers": [{"tool": "read_file", "mount": ["verify"]}],
        "behavior": {}
    })
}

fn reject(mutated: serde_json::Value, needle: &str) {
    let err = FaceProfile::from_value("t", &mutated)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains(needle),
        "the error must name {needle:?}: {err}"
    );
}

/// Value: protects=启动校验（漏写从静默变炸）— every rule has a negative
/// probe here: unknown names, bucket overlap/duplication, unreachable
/// triggered tools, out-of-bucket mount targets, illegal `when`/`on`
/// shapes, and unknown behavior keys all fail startup with a named error.
/// fails_when=a violation parses. why_new=the profile seam is new.
#[test]
fn every_validation_rule_fails_startup_with_a_named_error() {
    FaceProfile::from_value("t", &minimal()).expect("the fixture is valid");

    // Rule 1 — a name must be a known tool (a typo fails, like the old
    // deny validation).
    let mut v = minimal();
    v["tools"]["resident"][0] = json!("readfile");
    reject(v, "readfile");
    let mut v = minimal();
    v["triggers"][0]["tool"] = json!("edit_fil");
    reject(v, "edit_fil");
    let mut v = minimal();
    v["triggers"][0]["mount"][0] = json!("verfy");
    reject(v, "verfy");

    // Rule 2 — buckets are disjoint and duplicate-free.
    let mut v = minimal();
    v["tools"]["deferred"][0]["name"] = json!("read_file");
    reject(v, "read_file");
    let mut v = minimal();
    v["tools"]["triggered"] = json!(["verify", "verify"]);
    reject(v, "verify");

    // Rule 3 — every triggered tool is mounted by some trigger row.
    let mut v = minimal();
    v["triggers"] = json!([]);
    reject(v, "unreachable");

    // Rule 4 — a trigger's `tool` is known and its `mount` targets sit in
    // the triggered bucket.
    let mut v = minimal();
    v["triggers"][0]["mount"] = json!(["verify", "web_fetch"]);
    reject(v, "web_fetch");

    // Rule 5 — shapes.
    let mut v = minimal();
    v["triggers"][0]["when"] = json!({"pty": "yes"});
    reject(v, "when");
    let mut v = minimal();
    v["triggers"][0] = json!({"on": "file_watch", "mount": ["verify"]});
    reject(v, "file_watch");
    let mut v = minimal();
    v["triggers"][0]["on"] = json!("window_rotation");
    reject(v, "tool");
    let mut v = minimal();
    v["triggers"][0] = json!({"mount": ["verify"]});
    reject(v, "needs one of");
    let mut v = minimal();
    v["triggers"][0]["mount"] = json!([]);
    reject(v, "mount");
    let mut v = minimal();
    v["behavior"] = json!({"wrap_up_window": 3});
    reject(v, "wrap_up_window");
}

/// Value: protects=方案 A 的 when 匹配 — boolean equality only, a missing
/// argument reads false, multiple conditions AND together. fails_when=the
/// match loosens to "any" or a missing param counts as true.
#[test]
fn when_rows_match_boolean_equality_only() {
    let mut v = minimal();
    v["triggers"] = json!([
        {"tool": "execute_command", "when": {"pty": true, "quiet": false},
         "mount": ["verify"]}
    ]);
    v["tools"]["resident"] = json!(["execute_command"]);
    v["tools"]["triggered"] = json!(["verify"]);
    let face = FaceProfile::from_value("t", &v).unwrap();
    assert_eq!(
        face.mounts_for_call("execute_command", &json!({"pty": true})),
        vec!["verify"],
        "quiet missing reads false — the declared `quiet: false` matches"
    );
    assert!(
        face.mounts_for_call("execute_command", &json!({"pty": true, "quiet": true}))
            .is_empty(),
        "one flipped condition vetoes the mount"
    );
    assert!(
        face.mounts_for_call("execute_command", &json!({"pty": false}))
            .is_empty()
    );
    assert!(
        face.mounts_for_call("execute_command", &json!({}))
            .is_empty()
    );
    assert!(
        face.mounts_for_call("execute_command", &json!({"pty": "true"}))
            .is_empty(),
        "a non-bool never matches"
    );
}

/// Value: protects=duplicate trigger rows — the mounted set is a deduped
/// union in first-appearance order, so several rows sharing targets cannot
/// teach or mount a name twice. fails_when=duplicates leak through.
#[test]
fn overlapping_trigger_rows_union_deduped() {
    let mut v = minimal();
    v["tools"]["resident"] = json!(["read_file", "write_file"]);
    v["tools"]["triggered"] = json!(["verify", "diagnostics"]);
    v["triggers"] = json!([
        {"tool": "read_file", "mount": ["verify", "diagnostics"]},
        {"tool": "write_file", "mount": ["verify"]}
    ]);
    let face = FaceProfile::from_value("t", &v).unwrap();
    assert_eq!(
        face.mounts_for_call("read_file", &json!({})),
        vec!["verify", "diagnostics"]
    );
    let mut row_tool = None;
    for row in face.triggers() {
        if let TriggerRow::Tool { tool, .. } = row {
            row_tool = Some(tool.as_str());
        }
    }
    assert_eq!(row_tool, Some("write_file"));
}

/// Value: protects=the trigger-bucket reachability of the shipped faces
/// themselves — rule 3 holds for both embedded profiles (the fixtures are
/// the regression guard for the JSONs, which humans edit).
#[test]
fn both_embedded_faces_pass_their_own_reachability() {
    for face in [FaceProfile::face_default(), FaceProfile::face_lite()] {
        for name in face.triggered() {
            let covered = face
                .triggers()
                .iter()
                .any(|row| row.mounts().iter().any(|m| m == name));
            assert!(covered, "{}: `{name}` is unreachable", face.name());
        }
    }
}

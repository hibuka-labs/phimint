//! Tool-face profile pins (tool-face-profiles-design 2026-12-10): the two
//! embedded faces' identity, the loader's name/path seam, and the startup
//! validation's negative probes. The mechanism consumers pin their own
//! bytes in `tool_face.rs` / `prompt.rs` / `deferred.rs`.

use serde_json::json;

use crate::agent::faces::{EventKind, FaceProfile, TriggerRow};

/// Value: protects=the shipped face's identity — face-default is 7 resident
/// / 7 named-only / 3 event-mounted; RepoMap rejoins the resident face
/// 2026-12-26 (it was dead behind ToolSearch: 7/454 sessions used it vs.
/// 118/344 when it rode the face), CurrentModel and Diagnostics withdrawn
/// 2026-12-21 (identity is stamped directly, code checks are a hidden push
/// layer). fails_when=any name, capability or trigger mapping drifts.
/// why_new=the profile is new. seam=embedded JSON; no_claim=optimality.
#[test]
fn face_default_is_the_shipped_7_7_3_verbatim() {
    let face = FaceProfile::face_default();
    assert_eq!(face.name(), "face-default");
    let resident: Vec<&str> = face.resident().collect();
    assert_eq!(
        resident,
        vec![
            "ToolSearch",
            "AskUser",
            "Read",
            "Edit",
            "Shell",
            "Cell",
            "RepoMap",
        ],
        "7 resident tools: the four organs + the two face mechanics + RepoMap (re-pinned 2026-12-26)"
    );
    assert_eq!(
        face.deferred().len(),
        7,
        "round 2: agent 4->1, notes 2->1 (triggered), task 3->1 (triggered); CurrentModel withdrawn"
    );
    assert_eq!(face.deferred()[0].name, "ViewImage");
    assert_eq!(face.deferred()[0].capability, "read a picture's contents");
    assert_eq!(face.deferred()[1].name, "Agent");
    assert_eq!(
        face.deferred()[1].capability,
        "delegate independent work to a sub-agent"
    );
    assert_eq!(face.deferred()[6].name, "WebFetch");
    assert_eq!(face.deferred()[6].capability, "fetch a web page as text");
    let triggered: Vec<&str> = face.triggered().collect();
    assert_eq!(
        triggered,
        vec!["History", "Notes"],
        "2 triggered tools (the task aggregates retired with the task tools, 2026-12-30)"
    );
    assert_eq!(
        face.triggers().len(),
        1,
        "the rotation row is the only trigger left"
    );
    assert_eq!(
        face.mounts_for_call("Edit", &json!({"mode": "replace"})),
        Vec::<&str>::new(),
        "edits grow no tool: code checks are hidden"
    );
    assert_eq!(face.mounts_for_call("Cell", &json!({})), Vec::<&str>::new());
    assert_eq!(
        face.mounts_for_call("Shell", &json!({"command": "ls"})),
        Vec::<&str>::new(),
        "a plain command must not drag the task bucket in"
    );
    assert_eq!(
        face.mounts_for_call("Shell", &json!({"command": "bash", "pty": true})),
        Vec::<&str>::new(),
        "a pty command mounts nothing: the task aggregates retired"
    );
    assert_eq!(
        face.mounts_for_call("Shell", &json!({"command": "sleep 1", "background": true})),
        Vec::<&str>::new(),
        "a background command mounts nothing: the task aggregates retired"
    );
    assert_eq!(
        face.mounts_for_event(EventKind::WindowRotation),
        vec!["History", "Notes"]
    );
    assert!(
        face.behavior().wrap_up_nudge.is_none(),
        "face-default declares nothing — config.json keeps its say"
    );
}

/// Value: protects=the batch face — face-lite pins 6/7/3 + wrap-up nudge
/// off (the SWE 跑批 face, replacing the harness's `tool_face.deny` long
/// list); it now mirrors face-default's tool catalog minus `AskUser` (the
/// one unattended-stall hazard). fails_when=buckets, triggers or behavior
/// drift. why_new=the profile is new. seam=embedded JSON.
#[test]
// 6 resident / 7 deferred / 3 triggered — `AskUser` stays off the unattended
// face (a human picker would stall a batch); `ListFiles` is gone for every
// face; RepoMap rejoins the resident face 2026-12-26.
fn face_lite_is_the_6_7_2_batch_face() {
    let face = FaceProfile::face_lite();
    assert_eq!(face.name(), "face-lite");
    let resident: Vec<&str> = face.resident().collect();
    assert_eq!(
        resident,
        vec!["ToolSearch", "Read", "Edit", "Shell", "Cell", "RepoMap"]
    );
    assert_eq!(face.deferred().len(), 7, "7 named-only (mirrors default)");
    assert_eq!(face.triggered().count(), 2);
    assert_eq!(
        face.behavior().wrap_up_nudge,
        Some(crate::agent::wrap_up::WrapUpWindow::Off),
        "an unattended run never gets the wrap-up nudge"
    );
    assert_eq!(
        face.triggers().len(),
        1,
        "lite is the window_rotation row alone (task rows retired 2026-12-30)"
    );
    assert!(
        face.opener_on(),
        "ToolSearch rides the batch face; named-only tools open on demand"
    );
    assert!(
        !face.has("AskUser"),
        "AskUser stays off the unattended face"
    );
}

/// Value: protects=the `--no-ask-user` seam — stripping a tool off a loaded
/// face removes it from every bucket and every trigger mount, leaving the
/// rest of the face's decision record untouched (the flag must change only
/// the picker). fails_when=the name survives anywhere on the copy, or an
/// unrelated name/mount moves with it. why_new=the seam is new.
/// seam=`FaceProfile::without_tool`; no_claim=what the run does with the
/// stripped face (tool_face.rs pins the wire).
#[test]
fn the_no_ask_strip_removes_one_name_and_nothing_else() {
    let stripped = FaceProfile::face_default().without_tool("AskUser");
    assert!(
        !stripped.has("AskUser"),
        "the picker must leave every bucket"
    );
    assert_eq!(
        stripped.resident().collect::<Vec<_>>(),
        vec!["ToolSearch", "Read", "Edit", "Shell", "Cell", "RepoMap"],
        "the resident set is face-default minus AskUser"
    );
    assert_eq!(
        stripped.deferred().len(),
        7,
        "the named-only roster is intact"
    );
    assert_eq!(
        stripped.triggered().count(),
        2,
        "the trigger bucket is intact"
    );
    assert_eq!(stripped.triggers().len(), 1, "no trigger row is left empty");
    assert_eq!(
        stripped.mounts_for_event(EventKind::WindowRotation),
        vec!["History", "Notes"],
        "trigger mounts keep their names"
    );
    assert_eq!(
        stripped.behavior().wrap_up_nudge,
        FaceProfile::face_default().behavior().wrap_up_nudge,
        "behavior is not the flag's business"
    );
    // The source face is untouched: the strip is a copy, not a mutation.
    assert!(FaceProfile::face_default().has("AskUser"));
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
            "resident": ["Read"],
            "deferred": [{"name": "WebFetch", "capability": "fetch a web page as text"}],
            "triggered": ["History"]
        },
        "triggers": [{"tool": "Read", "mount": ["History"]}],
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
    // Withdrawn tools cannot be resurrected by a profile either.
    for gone in ["CurrentModel", "Diagnostics"] {
        let mut v = minimal();
        v["tools"]["resident"][0] = json!(gone);
        reject(v, gone);
    }
    let mut v = minimal();
    v["triggers"][0]["tool"] = json!("edit_fil");
    reject(v, "edit_fil");
    let mut v = minimal();
    v["triggers"][0]["mount"][0] = json!("verfy");
    reject(v, "verfy");

    // Rule 2 — buckets are disjoint and duplicate-free.
    let mut v = minimal();
    v["tools"]["deferred"][0]["name"] = json!("Read");
    reject(v, "Read");
    let mut v = minimal();
    v["tools"]["triggered"] = json!(["History", "History"]);
    reject(v, "History");

    // Rule 3 — every triggered tool is mounted by some trigger row.
    let mut v = minimal();
    v["triggers"] = json!([]);
    reject(v, "unreachable");

    // Rule 4 — a trigger's `tool` is known and its `mount` targets sit in
    // the triggered bucket.
    let mut v = minimal();
    v["triggers"][0]["mount"] = json!(["History", "WebFetch"]);
    reject(v, "WebFetch");

    // Rule 5 — shapes.
    let mut v = minimal();
    v["triggers"][0]["when"] = json!({"pty": "yes"});
    reject(v, "when");
    let mut v = minimal();
    v["triggers"][0] = json!({"on": "file_watch", "mount": ["History"]});
    reject(v, "file_watch");
    let mut v = minimal();
    v["triggers"][0]["on"] = json!("window_rotation");
    reject(v, "tool");
    let mut v = minimal();
    v["triggers"][0] = json!({"mount": ["History"]});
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
        {"tool": "Shell", "when": {"pty": true, "quiet": false},
         "mount": ["History"]}
    ]);
    v["tools"]["resident"] = json!(["Shell"]);
    v["tools"]["triggered"] = json!(["History"]);
    let face = FaceProfile::from_value("t", &v).unwrap();
    assert_eq!(
        face.mounts_for_call("Shell", &json!({"pty": true})),
        vec!["History"],
        "quiet missing reads false — the declared `quiet: false` matches"
    );
    assert!(
        face.mounts_for_call("Shell", &json!({"pty": true, "quiet": true}))
            .is_empty(),
        "one flipped condition vetoes the mount"
    );
    assert!(
        face.mounts_for_call("Shell", &json!({"pty": false}))
            .is_empty()
    );
    assert!(face.mounts_for_call("Shell", &json!({})).is_empty());
    assert!(
        face.mounts_for_call("Shell", &json!({"pty": "true"}))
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
    v["tools"]["resident"] = json!(["Read", "Edit"]);
    v["tools"]["triggered"] = json!(["History", "Notes"]);
    v["triggers"] = json!([
        {"tool": "Read", "mount": ["History", "Notes"]},
        {"tool": "Edit", "mount": ["History"]}
    ]);
    let face = FaceProfile::from_value("t", &v).unwrap();
    assert_eq!(
        face.mounts_for_call("Read", &json!({})),
        vec!["History", "Notes"]
    );
    let mut row_tool = None;
    for row in face.triggers() {
        if let TriggerRow::Tool { tool, .. } = row {
            row_tool = Some(tool.as_str());
        }
    }
    assert_eq!(row_tool, Some("Edit"));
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

/// Value: protects=the task trio stays retired (shell-single-tool §7 废工具
///   回归) — Task/TaskOutput/TaskCancel are absent from the universe, no fold
///   folds into them (a dead-end fold), and no embedded face names them.
///   fails_when=a name reappears in KNOWN_TOOLS, a rename target, or a face
///   JSON. why_new=the removal shipped without a dedicated negative pin;
///   roster bytes alone green-light a resurrected name on another face.
///   seam=the name lists; no_claim=runtime registration (build gates that).
#[test]
fn the_task_trio_stays_retired() {
    const RETIRED: [&str; 3] = ["Task", "TaskOutput", "TaskCancel"];

    for name in RETIRED {
        assert!(
            !crate::agent::faces::KNOWN_TOOLS.contains(&name),
            "`{name}` is back in KNOWN_TOOLS — retired names must never resurrect"
        );
    }

    for (old, new) in crate::agent::build_tools::tool_renames() {
        for name in RETIRED {
            assert_ne!(
                new.as_str(),
                name,
                "rename fold `{old}` -> `{name}` folds into a retired name"
            );
        }
    }

    for (face_name, json) in crate::agent::faces::EMBEDDED {
        for name in RETIRED {
            assert!(
                !json.contains(&format!("\"{name}\"")),
                "embedded face `{face_name}` names retired `{name}`"
            );
        }
    }
}

/// Value: protects=the withdrawn and pre-PascalCase names stay retired —
///   `search`/`verify`/`write_file` (four-organ face, 2026-12-20),
///   `followup_task` (2026-12-31) and the snake_case wire names the
///   PascalCase wave replaced are absent from the universe, nothing folds
///   into them, and no embedded face names them.
///   fails_when=a dead name reappears in KNOWN_TOOLS, as a rename target,
///   or in a face JSON.
///   seam=the name lists; no_claim=runtime registration (build gates that).
#[test]
fn withdrawn_and_renamed_names_stay_retired() {
    const RETIRED: [&str; 8] = [
        "search",
        "verify",
        "write_file",
        "followup_task",
        "read_file",
        "edit_file",
        "execute_command",
        "code_cell",
    ];

    for name in RETIRED {
        assert!(
            !crate::agent::faces::KNOWN_TOOLS.contains(&name),
            "`{name}` is back in KNOWN_TOOLS — retired names must never resurrect"
        );
    }

    for (old, new) in crate::agent::build_tools::tool_renames() {
        for name in RETIRED {
            assert_ne!(
                new.as_str(),
                name,
                "rename fold `{old}` -> `{name}` folds into a retired name"
            );
        }
    }

    for (face_name, json) in crate::agent::faces::EMBEDDED {
        for name in RETIRED {
            assert!(
                !json.contains(&format!("\"{name}\"")),
                "embedded face `{face_name}` names retired `{name}`"
            );
        }
    }
}

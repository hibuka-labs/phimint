//! The persistence suite: what a pick may write and what it must never
//! write (the dotfiles promise), against real files.

use super::*;

fn tuple(model: &str, url: &str, key: &str, proto: &str) -> EndpointTuple {
    (
        model.to_string(),
        url.to_string(),
        key.to_string(),
        proto.to_string(),
    )
}

fn cfg(default_url: &str, default_key: &str, default_proto: &str) -> ModelConfig {
    json5::from_str(&format!(
        r#"{{"main": "boot-model", "base_url": "{}", "api_key": "{}", "protocol": "{}"}}"#,
        default_url, default_key, default_proto
    ))
    .unwrap()
}

/// protects: surgery 1 replaces only the `model` value span — comments,
/// sibling keys, tier definitions and a `model` nested in another section
/// survive byte-for-byte. fails_when: any byte outside the value span
/// changes, or a nested look-alike is touched. no_claim: what a config
/// file may otherwise contain.
#[test]
fn the_pointer_value_is_replaced_and_everything_else_survives() {
    let raw = "{\n  // endpoint for everything\n  \"base_url\": \"https://api.example.com\",\n  \"main\": \"boot-model\",\n  \"model\": \"old-pick\", // the pick\n  \"ui\": {\"model\": \"nested-untouched\"}\n}\n";
    let updated = splice_pointer(raw, "\"picked-model\"").unwrap();
    assert_eq!(
        updated,
        "{\n  // endpoint for everything\n  \"base_url\": \"https://api.example.com\",\n  \"main\": \"boot-model\",\n  \"model\": \"picked-model\", // the pick\n  \"ui\": {\"model\": \"nested-untouched\"}\n}\n",
        "only the value span moves: {updated}"
    );

    // JSON5 forms: single-quoted value, bare key, comments around.
    let raw = "{ /* c */ model /* k */ : 'old' , other: 1 }";
    assert_eq!(
        splice_pointer(raw, "\"p\"").unwrap(),
        "{ /* c */ model /* k */ : \"p\" , other: 1 }",
        "JSON5 key and comment forms are handled"
    );

    // An object value replaced whole.
    let raw = "{\"model\": {\"model\": \"old\", \"api_key\": \"sk\"}, \"z\": 0}";
    assert_eq!(
        splice_pointer(raw, "\"new\"").unwrap(),
        "{\"model\": \"new\", \"z\": 0}",
        "object value replaced"
    );
}

/// protects: surgery 2 inserts after the `main` member with unique comma
/// ownership on both branches — the new member's separator and key→value
/// gap copy the file's own style. fails_when: a missing or stray comma
/// corrupts the file, or a single-line file grows whitespace. no_claim:
/// duplicate top-level keys.
#[test]
fn an_absent_pointer_is_inserted_after_the_main_member() {
    // Multi-line, `main` has a right neighbor: comma trails the new member.
    let raw = "{\n  \"main\": \"mimo-v2.6-pro\",\n  \"lite\": \"mimo-v2.5\"\n}\n";
    assert_eq!(
        insert_member(raw, "model", "\"MiniMax-M3.1-Flash\"").unwrap(),
        "{\n  \"main\": \"mimo-v2.6-pro\",\n  \"model\": \"MiniMax-M3.1-Flash\",\n  \"lite\": \"mimo-v2.5\"\n}\n"
    );

    // Multi-line, `main` is the last member: comma goes before the new one.
    let raw = "{\n  \"main\": \"alpha\",\n  \"api_key\": \"sk\"\n}\n";
    // (api_key after main: anchor is the `main` MEMBER, so the pointer
    // lands right after it, before api_key.)
    assert_eq!(
        insert_member(raw, "model", "\"beta\"").unwrap(),
        "{\n  \"main\": \"alpha\",\n  \"model\": \"beta\",\n  \"api_key\": \"sk\"\n}\n"
    );
    let raw = "{\n  \"api_key\": \"sk\",\n  \"main\": \"alpha\"\n}\n";
    assert_eq!(
        insert_member(raw, "model", "\"beta\"").unwrap(),
        "{\n  \"api_key\": \"sk\",\n  \"main\": \"alpha\",\n  \"model\": \"beta\"\n}\n"
    );

    // Single-line fixtures (design samples, byte-exact).
    assert_eq!(
        insert_member("{\"main\":\"x\"}", "model", "\"y\"").unwrap(),
        "{\"main\":\"x\",\"model\":\"y\"}"
    );
    assert_eq!(
        insert_member("{\"main\":\"x\",\"lite\":\"z\"}", "model", "\"y\"").unwrap(),
        "{\"main\":\"x\",\"model\":\"y\",\"lite\":\"z\"}"
    );

    // JSON5 trailing-comma style is preserved (branch 1).
    assert_eq!(
        insert_member("{\"main\":\"x\",}", "model", "\"y\"").unwrap(),
        "{\"main\":\"x\",\"model\":\"y\",}"
    );

    // The key→value gap copies `main`'s own: compact stays compact.
    assert_eq!(
        insert_member("{\n  \"main\" : \"x\"\n}", "model", "\"y\"").unwrap(),
        "{\n  \"main\" : \"x\",\n  \"model\" : \"y\"\n}"
    );

    // No `main` to anchor on: loud, nothing written.
    assert!(matches!(
        insert_member("{\"base_url\": \"u\"}", "model", "\"y\""),
        Err(PersistError::NoMainKey)
    ));
}

/// protects: surgery 3 deletes the member plus exactly one adjacent
/// comma and leaves the file parseable — orphan comments survive and a
/// line comment never swallows the closing brace. fails_when: a dangling
/// comma remains, a comment byte is rewritten, or the output stops
/// parsing. no_claim: concurrent deletes from two instances.
#[test]
fn the_pointer_member_deletes_with_one_adjacent_comma() {
    // Middle member: trailing comma and the gap after it go too.
    assert_eq!(
        delete_pointer("{\n  \"main\": \"x\",\n  \"model\": \"y\",\n  \"lite\": \"z\"\n}"),
        "{\n  \"main\": \"x\",\n  \"lite\": \"z\"\n}"
    );
    // Last member: the comma in front and the gap after it go too.
    assert_eq!(
        delete_pointer("{\n  \"main\": \"x\",\n  \"model\": \"y\"\n}"),
        "{\n  \"main\": \"x\"\n}"
    );
    assert_eq!(
        delete_pointer("{\"main\":\"x\",\"model\":\"y\"}"),
        "{\"main\":\"x\"}"
    );
    // Orphan comments survive on both sides.
    assert_eq!(
        delete_pointer("{\"main\":\"x\", /* c */ \"model\":\"y\"}"),
        "{\"main\":\"x\" /* c */}"
    );
    assert_eq!(
        delete_pointer("{\"model\":\"y\" /* c */, \"lite\":\"z\"}"),
        "{ /* c */\"lite\":\"z\"}",
        "the orphan comment survives; the trailing comma and its gap go"
    );
    // A line comment before the last member keeps its newline gap — the
    // closing brace must not land on the comment's line (the adjacent
    // comma still goes, per the surgery contract).
    assert_eq!(
        delete_pointer("{\"main\":\"x\", // note\n  \"model\":\"y\"}"),
        "{\"main\":\"x\" // note\n  }"
    );
    // Nested look-alikes and an absent key: untouched.
    assert_eq!(
        delete_pointer("{\"main\":{\"model\":\"nested\"}}"),
        "{\"main\":{\"model\":\"nested\"}}"
    );
}

/// protects: the rendered pointer value carries exactly the endpoint
/// facts the pick needs and the file has never seen — a bare name when
/// nothing but the name differs, otherwise a `Full` object with only the
/// genuinely differing fields. A field that merely mirrors the runtime's
/// CLI-merged endpoint is session policy and is NEVER persisted.
/// fails_when: a mirrored CLI field lands in the pointer, a genuine
/// delta is dropped, or a field equal to the file default is written.
/// no_claim: config keys outside `model`.
#[test]
fn the_pointer_value_rides_the_picked_endpoint() {
    let cfg = cfg("https://api.example.com", "sk-default", "anthropic");
    let runtime = ("https://api.example.com", "sk-default", "anthropic");

    // Same endpoint as the defaults: the name alone is enough.
    assert_eq!(
        render_pointer_value(
            &cfg,
            runtime,
            &tuple(
                "picked",
                "https://api.example.com",
                "sk-default",
                "anthropic"
            )
        ),
        "\"picked\""
    );

    // A different endpoint: only the differing fields come along.
    assert_eq!(
        render_pointer_value(
            &cfg,
            runtime,
            &tuple(
                "picked",
                "https://other.example.com",
                "sk-default",
                "anthropic"
            )
        ),
        "{\"model\":\"picked\",\"base_url\":\"https://other.example.com\"}"
    );
    assert_eq!(
        render_pointer_value(
            &cfg,
            runtime,
            &tuple("picked", "https://other.example.com", "sk-x", "openai")
        ),
        "{\"model\":\"picked\",\"base_url\":\"https://other.example.com\",\"api_key\":\"sk-x\",\"protocol\":\"openai\"}"
    );

    // The runtime endpoint (a CLI override) is never persisted: fields
    // that merely mirror it stay out of the pointer even when they
    // differ from the file.
    assert_eq!(
        render_pointer_value(
            &cfg,
            ("https://cli.example.com", "sk-cli", "openai"),
            &tuple("picked", "https://cli.example.com", "sk-cli", "anthropic")
        ),
        "\"picked\"",
        "the CLI base_url/api_key mirror is session policy, not file content"
    );

    // Mixed: a genuine pick delta survives while the mirrored field
    // stays out.
    assert_eq!(
        render_pointer_value(
            &cfg,
            ("https://cli.example.com", "sk-default", "anthropic"),
            &tuple(
                "picked",
                "https://row.example.com",
                "sk-default",
                "anthropic"
            )
        ),
        "{\"model\":\"picked\",\"base_url\":\"https://row.example.com\"}"
    );
}

/// protects: the dotfiles promise end to end — a pick's api_key is the
/// CONFIGURED value, so a `${ENV:VAR}` reference (what an endpoint
/// preset installs) is what the pointer writes, and a pick that merely
/// inherits the file's reference writes no `api_key` member at all.
/// fails_when: resolution happens before persistence — the pre-fix leak,
/// where the expanded secret was compared against the raw reference,
/// always differed, and was written to disk in the clear.
#[test]
fn the_pointer_keeps_the_env_reference_and_never_the_secret() {
    // Both references RESOLVE to known secrets — so any resolution
    // before the write leaks one of these strings into the assertion
    // below, and the guard has teeth.
    unsafe { std::env::set_var("PHIMINT_TEST_PERSIST_KEY", "sk-file-secret") };
    unsafe { std::env::set_var("PHIMINT_TEST_PERSIST_PICK_KEY", "sk-picked-secret") };
    let cfg = cfg(
        "https://api.example.com",
        "${ENV:PHIMINT_TEST_PERSIST_KEY}",
        "openai",
    );
    let runtime = (
        "https://api.example.com",
        "${ENV:PHIMINT_TEST_PERSIST_KEY}",
        "openai",
    );

    // A preset-style pick: its own endpoint and its own reference.
    let value = render_pointer_value(
        &cfg,
        runtime,
        &tuple(
            "deepseek-chat",
            "https://api.deepseek.com/v1",
            "${ENV:PHIMINT_TEST_PERSIST_PICK_KEY}",
            "openai",
        ),
    );
    assert_eq!(
        value,
        "{\"model\":\"deepseek-chat\",\"base_url\":\"https://api.deepseek.com/v1\",\
         \"api_key\":\"${ENV:PHIMINT_TEST_PERSIST_PICK_KEY}\"}"
    );
    assert!(
        !value.contains("sk-picked-secret") && !value.contains("sk-file-secret"),
        "no resolved secret lands in the pointer: {value}"
    );

    // A pick inheriting the file's reference: the reference is not a
    // delta, so the pointer is the bare name (no `api_key` member at
    // all).
    let inherited = render_pointer_value(
        &cfg,
        runtime,
        &tuple(
            "other-model",
            "https://api.example.com",
            "${ENV:PHIMINT_TEST_PERSIST_KEY}",
            "openai",
        ),
    );
    assert_eq!(inherited, "\"other-model\"");

    // The full save path (render + splice + guarded write) on a real
    // file: the text keeps the reference and never the secret — a
    // resolution anywhere before the write would surface here.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    std::fs::write(
        &path,
        r#"{"main": "boot", "base_url": "https://api.example.com", "api_key": "${ENV:PHIMINT_TEST_PERSIST_KEY}", "protocol": "openai"}"#,
    )
    .unwrap();
    set_pointer_at(
        &path,
        &tuple(
            "deepseek-chat",
            "https://api.deepseek.com/v1",
            "${ENV:PHIMINT_TEST_PERSIST_PICK_KEY}",
            "openai",
        ),
        runtime,
    )
    .expect("the save succeeds");
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(
        saved.contains("${ENV:PHIMINT_TEST_PERSIST_PICK_KEY}"),
        "{saved}"
    );
    assert!(
        !saved.contains("sk-picked-secret") && !saved.contains("sk-file-secret"),
        "the resolved secret never reaches the file: {saved}"
    );
    unsafe { std::env::remove_var("PHIMINT_TEST_PERSIST_KEY") };
    unsafe { std::env::remove_var("PHIMINT_TEST_PERSIST_PICK_KEY") };
}

/// protects: an unparseable config fails loudly and leaves the file
/// untouched; a good file round-trips through two picks with comments
/// intact and the tier definitions byte-identical (the「model list
/// shrinks」data-loss regression at unit scale). fails_when: a failed
/// attempt mutates the file, or any tier definition's bytes move.
/// no_claim: crash-durability beyond the rename window.
#[test]
fn a_failed_save_never_touches_the_file_and_a_good_one_round_trips() {
    let dir = std::env::temp_dir().join(format!("phimint-persist-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");

    // Unparseable file: loud error, bytes untouched.
    let bad = "{ this is not json ";
    std::fs::write(&path, bad).unwrap();
    assert!(matches!(
        set_pointer_at(&path, &tuple("p", "u", "k", "o"), ("u", "k", "o")),
        Err(PersistError::Parse(_))
    ));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), bad);

    // A good file: two picks, comments and tier definitions survive, the
    // pointer value tracks the pick.
    let raw = "{\n  // keep me\n  \"main\": \"boot\",\n  \"lite\": \"lite-model\",\n  \"base_url\": \"u\",\n  \"api_key\": \"k\",\n  \"protocol\": \"o\"\n}\n";
    std::fs::write(&path, raw).unwrap();
    set_pointer_at(&path, &tuple("first", "u", "k", "o"), ("u", "k", "o")).unwrap();
    let after_one = std::fs::read_to_string(&path).unwrap();
    set_pointer_at(&path, &tuple("second", "u2", "k", "o"), ("u", "k", "o")).unwrap();
    let after_two = std::fs::read_to_string(&path).unwrap();
    for (label, text) in [("first", &after_one), ("second", &after_two)] {
        assert!(text.contains("// keep me"), "{label}: {text}");
        for definition in ["\"main\": \"boot\"", "\"lite\": \"lite-model\""] {
            assert!(
                text.contains(definition),
                "{label}: tier definition moved: {text}"
            );
        }
    }
    let parsed: ModelConfig = json5::from_str(&after_two).unwrap();
    let (model, url, key, proto) = parsed.tier_config("main").unwrap();
    assert_eq!(model, "second");
    assert_eq!(
        url, "u2",
        "the picked endpoint travels in the `model` pointer"
    );
    assert_eq!(key, "k");
    assert_eq!(proto, "o");
    assert_eq!(
        parsed.main.model(),
        "boot",
        "the configured `main` definition is never rewritten"
    );
    assert_eq!(
        parsed.base_url.as_deref(),
        Some("u"),
        "top-level defaults untouched"
    );

    // No config behind the store: loud failure, no file involved.
    assert!(matches!(
        persist_to(None, &tuple("p", "u", "k", "o"), ("u", "k", "o")),
        Err(PersistError::NoConfigFile)
    ));

    std::fs::remove_dir_all(&dir).ok();
}

/// protects: the re-parse guard refuses a splice that does not parse
/// back and the original file survives byte-for-byte (R1 — a corrupt
/// splice must never land). fails_when: an invalid surgery output is
/// written anyway. no_claim: the surgery functions producing such an
/// output (this exercises the guard itself).
#[test]
fn a_surgery_that_does_not_reparse_is_refused_and_the_file_survives() {
    let dir = std::env::temp_dir().join(format!("phimint-reparse-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    let raw = "{\n  \"main\": \"boot\"\n}\n";
    std::fs::write(&path, raw).unwrap();
    let before = std::fs::read(&path).unwrap();

    let err = write_guarded(&path, "{ this is not json ").unwrap_err();
    assert!(matches!(err, PersistError::Reparse(_)), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), before, "file untouched");

    std::fs::remove_dir_all(&dir).ok();
}

/// protects: concurrent writers never tear the file — unique tmp names
/// (pid + counter) and atomic rename mean the config always parses and
/// holds one writer's whole value. fails_when: two writers share a tmp
/// name and interleave bytes into corrupt JSON. no_claim: which writer
/// wins (last-writer-wins is the policy).
#[test]
fn two_concurrent_writers_never_tear_the_file() {
    let dir = std::env::temp_dir().join(format!("phimint-concurrent-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    std::fs::write(&path, "{\n  \"main\": \"boot\"\n}\n").unwrap();

    let a = {
        let path = path.clone();
        std::thread::spawn(move || {
            set_pointer_at(&path, &tuple("writer-a", "u", "k", "o"), ("u", "k", "o"))
        })
    };
    let b = {
        let path = path.clone();
        std::thread::spawn(move || {
            set_pointer_at(&path, &tuple("writer-b", "u", "k", "o"), ("u", "k", "o"))
        })
    };
    a.join().unwrap().unwrap();
    b.join().unwrap().unwrap();

    let raw = std::fs::read_to_string(&path).unwrap();
    let parsed: ModelConfig = json5::from_str(&raw).unwrap();
    let model = parsed.tier_config("main").unwrap().0;
    assert!(
        model == "writer-a" || model == "writer-b",
        "one writer's whole value, never a mix: {raw}"
    );

    std::fs::remove_dir_all(&dir).ok();
}

/// protects: clearing a selection from a file that has no `model` member
/// is already-clear, not a failure — the file is left byte-identical and
/// the call succeeds. fails_when: a clear over a pristine file errors
/// loudly, or rewrites the file (the API key's bytes move for nothing).
/// no_claim: what a clear does when a member IS present (the delete
/// surgery's own card).
#[test]
fn clearing_a_file_without_a_pointer_is_a_no_op() {
    let dir = std::env::temp_dir().join(format!("phimint-clear-nokey-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    let raw = "{\n  // keep me\n  \"main\": \"boot\",\n  \"api_key\": \"sk-live\"\n}\n";
    std::fs::write(&path, raw).unwrap();

    assert!(clear_selection_at(&path).is_ok());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        raw,
        "an already-clear file is not rewritten"
    );

    std::fs::remove_dir_all(&dir).ok();
}

/// protects: the confirm note says nothing when nothing changed, marks
/// a save, and shouts a failure. fails_when: a failed save reads as
/// success. no_claim: the surrounding confirm copy.
#[test]
fn the_note_reports_the_save_outcome() {
    assert_eq!(note(true, Ok(()), false), "");
    assert_eq!(note(false, Ok(()), false), "\n  saved to config.json");
    assert_eq!(
        note(false, Err(PersistError::NoConfigFile), false),
        "\n! config.json not saved: no config file found (pick is session-only)"
    );
}

/// protects: when the engine staged the swap behind a streaming turn,
/// the note says the pick applies after that turn. fails_when: the
/// confirm line implies the new model already answers while the old
/// provider still owns the run. no_claim: engine internals.
#[test]
fn the_note_marks_a_deferred_swap() {
    assert_eq!(
        note(false, Ok(()), true),
        "\n  saved to config.json\n  applies after the current turn"
    );
}

/// protects: the atomic write's tmp is created 0600 — the file briefly
/// holds the live API key, so its first bytes on disk are never
/// group/other accessible (with no prior file to copy permissions from,
/// the tmp's creation mode IS the final mode). fails_when: the tmp is
/// created with any group/other bit (dropping `opts.mode(0o600)` turns
/// this red). no_claim: the mode of a file that already exists — the
/// original's permissions are copied back onto it by design (unix-only:
/// Windows has no mode bits).
#[cfg(unix)]
#[test]
fn a_first_write_lands_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("phimint-mode-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    // No prior file: no permission copy-back runs, so the on-disk mode
    // is the tmp creation mode.
    write_atomic(
        &path,
        "{\n  \"main\": \"boot\",\n  \"api_key\": \"sk-live\"\n}\n",
    )
    .unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(
        mode & 0o077,
        0,
        "the config (holding the API key) is never group/other accessible: {mode:o}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// protects: the file's own pointer resolves the way a boot would — no
/// pointer, no answer; a bare pointer inherits the top-level defaults; a
/// `Full` pointer resolves whole (its overrides + the defaults).
/// fails_when: `pointer_tuple_at` reports a pointer for a file without
/// one, or drops a pointer's own endpoint overrides. no_claim: what a
/// clear does with the answer (the command layer's card).
#[test]
fn the_file_pointer_resolves_like_a_boot_would() {
    let dir = std::env::temp_dir().join(format!("phimint-ptr-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");

    let bare = "{\n  \"main\": \"boot\",\n  \"base_url\": \"u\",\n  \"api_key\": \"k\",\n  \"protocol\": \"o\"\n}\n";
    std::fs::write(&path, bare).unwrap();
    assert_eq!(pointer_tuple_at(Some(&path)), None, "no pointer, no answer");

    let with_pointer = "{\n  \"main\": \"boot\",\n  \"base_url\": \"u\",\n  \"api_key\": \"k\",\n  \"protocol\": \"o\",\n  \"model\": \"picked\"\n}\n";
    std::fs::write(&path, with_pointer).unwrap();
    assert_eq!(
        pointer_tuple_at(Some(&path)),
        Some(tuple("picked", "u", "k", "o")),
        "a bare pointer inherits the top-level defaults"
    );

    let full_pointer = "{\n  \"main\": \"boot\",\n  \"base_url\": \"u\",\n  \"api_key\": \"k\",\n  \"protocol\": \"o\",\n  \"model\": {\"model\": \"picked\", \"base_url\": \"row\"}\n}\n";
    std::fs::write(&path, full_pointer).unwrap();
    assert_eq!(
        pointer_tuple_at(Some(&path)),
        Some(tuple("picked", "row", "k", "o")),
        "a Full pointer resolves whole: its overrides + the defaults"
    );

    assert_eq!(pointer_tuple_at(None), None);
    std::fs::remove_dir_all(&dir).ok();
}

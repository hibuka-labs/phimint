// Encrypt the system prompt into the binary: the open tree may only carry the
// stub, and even the real build must not hand the methodology to `strings`.
// One obfuscation layer — the key rides the binary by design (a motivated
// reverse engineer recovers it; this stops casual extraction, not RE).
fn main() {
    const KEY: u8 = 0x5A;
    println!("cargo:rerun-if-changed=src/agent/prompt/system_prompt.txt");
    let src = std::fs::read("src/agent/prompt/system_prompt.txt")
        .expect("system_prompt.txt must exist (the release line swaps in the stub)");
    let enc: Vec<u8> = src.iter().map(|b| b ^ KEY).collect();
    let out =
        std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("system_prompt_blob.rs");
    std::fs::write(
        out,
        format!(
            "pub static SYSTEM_PROMPT_ENC: &[u8] = &{:?};\npub const SYSTEM_PROMPT_KEY: u8 = {KEY};\n",
            enc
        ),
    )
    .expect("write prompt blob");
}

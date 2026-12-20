// Encrypt the system prompts into the binary: the open tree may only carry the
// stub, and even the real build must not hand the methodology to `strings`.
// One obfuscation layer — the key rides the binary by design (a motivated
// reverse engineer recovers it; this stops casual extraction, not RE).
//
// Three styles ship (`principle` / `balanced` / `scaffold`); the product picks
// one at engine build time from the effective main model (see
// `agent::prompt::resolve_prompt_style`). All three share the same key; the
// release line swaps the stub in for every path (deploy/oss-sanitize.sh).
fn main() {
    const KEY: u8 = 0x5A;
    const FILES: [(&str, &str); 3] = [
        ("system_prompt_principle.txt", "SYSTEM_PROMPT_PRINCIPLE_ENC"),
        ("system_prompt_balanced.txt", "SYSTEM_PROMPT_BALANCED_ENC"),
        ("system_prompt_scaffold.txt", "SYSTEM_PROMPT_SCAFFOLD_ENC"),
    ];
    let mut out = String::new();
    for (file, ident) in FILES {
        let path = format!("src/agent/prompt/{file}");
        println!("cargo:rerun-if-changed={path}");
        let src = std::fs::read(&path)
            .unwrap_or_else(|_| panic!("{file} must exist (the release line swaps in the stub)"));
        let enc: Vec<u8> = src.iter().map(|b| b ^ KEY).collect();
        out.push_str(&format!("pub static {ident}: &[u8] = &{:?};\n", enc));
    }
    out.push_str(&format!("pub const SYSTEM_PROMPT_KEY: u8 = {KEY};\n"));
    let target =
        std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("system_prompt_blob.rs");
    std::fs::write(target, out).expect("write prompt blob");
}

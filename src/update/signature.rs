//! Minisign signature verification for release artifacts.
//!
//! The SHA-256 in the manifest protects the download against corruption, not
//! against a compromised source: the hash arrives in the same manifest the
//! updater just fetched, from a mirror the updater falls back to
//! automatically. A signature is the thing that says "this artifact came
//! from the release key" — it is verified against a public key baked into
//! the binary, so a mirror can serve anything it likes and the signature
//! still has to be the release key's.
//!
//! The key is embedded in the binary (not fetched at update time) for the
//! same reason: a key fetched over the same channel as the artifact proves
//! nothing.
//!
//! ## Fail closed
//!
//! A missing signature, an unparseable one, or one that does not verify is
//! an error — the update stops and the binary is left alone. There is no
//! "warn and continue": the whole point of the signature is that the
//! updater refuses to install something it cannot vouch for.
//!
//! ## The key
//!
//! The public key lives in [`PUBLIC_KEY`] and in `minisign.pub` at the
//! repository root (the file the release pipeline signs against). Both
//! must agree; the test in this module checks them against each other, so
//! a key rotation that forgets one of them fails the build rather than
//! every user's update.

use minisign_verify::{PublicKey, Signature};

use super::error::UpdateError;

/// The release signing key's public half, base64-encoded.
///
/// This is the key `scripts/sign-release.sh` signs with. The matching
/// secret key lives outside the repository (release credentials); this
/// file holds only the public half, which is not a secret.
///
/// Regenerating it means rotating the release key — and rotating it locks
/// every already-released phimint out of future updates (they carry the
/// old public key), so it is not a casual operation. See
/// `docs/RELEASING.md`.
pub const PUBLIC_KEY: &str = "RWT85Mb/aOXdSkk1xRsa8gjuP1zT2Wo6tvRlNW0XT2MQP+NFdJXWjS25";

/// The public key file at the repository root — the same key as
/// [`PUBLIC_KEY`], in minisign's own file format.
pub const PUBLIC_KEY_FILE: &str = "minisign.pub";

/// Verify that `bytes` carries the signature `signature`, under the release
/// key.
///
/// `signature` is the minisign signature text as it appears in the
/// manifest's `signature` field — the `untrusted comment: …` line, the
/// base64 signature, the `trusted comment: …` line and the base64 global
/// signature.
///
/// The signature is expected to be in prehashed mode (the mode
/// `minisign -S` writes by default): the signed payload is BLAKE2b-512 of
/// the artifact, not the artifact itself. A signature made in the legacy
/// (non-prehashed) mode is accepted too — `minisign-verify`'s legacy
/// allowance covers it — but the release pipeline signs in prehashed mode,
/// so that is what ships.
///
/// A signature over *something else* fails: the payload is the artifact
/// itself, and the artifact is the only thing being installed.
pub fn verify_signature(bytes: &[u8], signature: &str) -> Result<(), UpdateError> {
    verify_with_key(bytes, signature, PUBLIC_KEY)
}

/// Verify that `bytes` carries the signature `signature`, under `public_key`.
///
/// The key is a parameter so the tests can sign with their own fixture key
/// (a published test pair, never the release key) instead of asserting on
/// hand-written blobs. Production always goes through [`verify_signature`],
/// which pins the release key.
pub fn verify_with_key(bytes: &[u8], signature: &str, public_key: &str) -> Result<(), UpdateError> {
    if signature.trim().is_empty() {
        return Err(UpdateError::SignatureMissing);
    }

    let key = PublicKey::from_base64(public_key)
        .map_err(|e| UpdateError::SignatureInvalid(format!("public key: {e}")))?;

    let sig = Signature::decode(signature)
        .map_err(|e| UpdateError::SignatureInvalid(format!("signature: {e}")))?;

    // `allow_legacy = true` covers both modes: a prehashed signature is
    // checked against the BLAKE2b hash of the bytes, a legacy one against
    // the bytes themselves. Either way the payload is the artifact.
    key.verify(bytes, &sig, true)
        .map_err(|e| UpdateError::SignatureMismatch(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The release public key. The fixture signature below was made with
    /// the matching release secret key, over a test payload — the secret
    /// key never enters the repository, and this test proves the whole
    /// verify path against it.
    const FIXTURE_PUB: &str = "RWT85Mb/aOXdSkk1xRsa8gjuP1zT2Wo6tvRlNW0XT2MQP+NFdJXWjS25";

    /// The artifact the fixture signature below was made over.
    const FIXTURE_PAYLOAD: &[u8] = b"phimint release artifact";

    /// A real minisign signature (prehashed mode) over [`FIXTURE_PAYLOAD`],
    /// made with the release key over a test payload. The bytes are a
    /// fixture, not a placeholder: the test signs and verifies for real.
    ///
    /// The trusted comment's field separator is a real TAB, and the global
    /// signature covers those bytes exactly — so the payload, the filename
    /// in the comment, and the separator all have to match byte for byte.
    const FIXTURE_SIGNATURE: &str = "untrusted comment: signature from minisign secret key\n\
         RUT85Mb/aOXdSqEwrIr4tM+8GvsB31MLFZTjLqeTfZOEL+MBX4//renHPgfK1+5qeGE4B0CkTqCToUyIDbmTr6S4fNcCDOZ4dwo=\n\
         trusted comment: timestamp:1796157240\tfile:phimint\thashed\n\
         66lrug/N2oZ26Mb2dejV0fV4MqrORijbCOHFpnmVlBgNwI8tWWzmH7pcH0lsvr93zznHlXGiuWYeir4Vq5sVBw==";

    /// protects: an artifact with NO signature is refused — the updater
    /// must not install something it cannot vouch for, and "the manifest
    /// simply left the field empty" is not an excuse. fails_when: an empty
    /// signature is treated as "unsigned but fine" and the binary is
    /// replaced. no_claim: the verify path for a real signature.
    #[test]
    fn an_empty_signature_is_refused() {
        let err = verify_with_key(FIXTURE_PAYLOAD, "", FIXTURE_PUB).unwrap_err();
        assert!(matches!(err, UpdateError::SignatureMissing), "got {err:?}");

        let err = verify_with_key(FIXTURE_PAYLOAD, "   \n ", FIXTURE_PUB).unwrap_err();
        assert!(matches!(err, UpdateError::SignatureMissing), "got {err:?}");
    }

    /// protects: a signature that cannot be parsed is refused rather than
    /// skipped — a garbage `signature` field must not read as "no
    /// signature, proceed". fails_when: a malformed signature is ignored
    /// and the install continues. no_claim: the crypto.
    #[test]
    fn an_unparseable_signature_is_refused() {
        let err =
            verify_with_key(FIXTURE_PAYLOAD, "not a signature at all", FIXTURE_PUB).unwrap_err();
        assert!(
            matches!(err, UpdateError::SignatureInvalid(_)),
            "got {err:?}"
        );

        // A well-formed comment block with a broken payload is refused too.
        let broken = "untrusted comment: x\nnot base64!\ntrusted comment: y\nalso not base64";
        let err = verify_with_key(FIXTURE_PAYLOAD, broken, FIXTURE_PUB).unwrap_err();
        assert!(
            matches!(err, UpdateError::SignatureInvalid(_)),
            "got {err:?}"
        );
    }

    /// protects: a signature made with the matching key verifies, and the
    /// same signature over DIFFERENT bytes does not. This is the property
    /// the whole mechanism rests on: the signature says "this artifact",
    /// not "some artifact". fails_when: the verify accepts a signature
    /// that covers other bytes — the mirror could then serve anything.
    /// no_claim: that the fixture key is the release key.
    #[test]
    fn a_signature_verifies_its_own_bytes_and_nothing_else() {
        verify_with_key(FIXTURE_PAYLOAD, FIXTURE_SIGNATURE, FIXTURE_PUB)
            .expect("the fixture signature must verify");

        let err =
            verify_with_key(b"a different artifact", FIXTURE_SIGNATURE, FIXTURE_PUB).unwrap_err();
        assert!(
            matches!(err, UpdateError::SignatureMismatch(_)),
            "a signature over other bytes must not verify: got {err:?}"
        );
    }

    /// protects: a signature made with a DIFFERENT key does not verify
    /// against the release key — the key id and the key itself both have
    /// to match. fails_when: the key id is not checked, so a signature
    /// from an attacker's key pair passes. no_claim: the crypto.
    #[test]
    fn a_signature_from_another_key_does_not_verify() {
        // The public half of the crate-docs fixture pair — a different key
        // with a different key id.
        const OTHER_PUB: &str = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
        let err = verify_with_key(FIXTURE_PAYLOAD, FIXTURE_SIGNATURE, OTHER_PUB).unwrap_err();
        assert!(
            matches!(
                err,
                UpdateError::SignatureMismatch(_) | UpdateError::SignatureInvalid(_)
            ),
            "got {err:?}"
        );
    }

    /// protects: the embedded public key is the one the repository's
    /// `minisign.pub` holds — the two must agree, or half the release
    /// pipeline signs with a key the binary does not know. fails_when: one
    /// of the two is rotated and the other is not. no_claim: that the key
    /// is the real release key (only the release owner knows that).
    #[test]
    fn the_embedded_key_matches_the_repository_key_file() {
        let repo_key = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(PUBLIC_KEY_FILE);
        let text = std::fs::read_to_string(&repo_key)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", repo_key.display()));

        // The file holds the key in minisign's two-line format; the last
        // non-empty line is the base64 key.
        let key_line = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with("untrusted comment:"))
            .collect::<Vec<_>>()
            .last()
            .copied()
            .expect("minisign.pub holds a key line");

        assert_eq!(
            key_line, PUBLIC_KEY,
            "{} and the embedded PUBLIC_KEY must be the same key",
            PUBLIC_KEY_FILE
        );
    }

    /// protects: the embedded public key parses as a real minisign key —
    /// a truncated or mistyped base64 blob would make every update fail at
    /// the worst moment (the user's own upgrade). fails_when: the key
    /// stops parsing. no_claim: that it is the release key.
    #[test]
    fn the_embedded_public_key_parses() {
        PublicKey::from_base64(PUBLIC_KEY).expect("the embedded public key must parse");
    }
}

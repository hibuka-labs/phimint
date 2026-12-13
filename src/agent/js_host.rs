//! The phimint side of the QuickJS backend's host-call seam.
//!
//! Every effect a JS cell performs crosses this type, on the host's runtime,
//! under the host's own policy. The sandbox itself has no filesystem and no
//! network: `sh.run` is the single gate everything real goes through, and it
//! runs the same commands the model could reach with `execute_command`.

#![cfg(feature = "code-exec-js")]

use codexec_js::HostCalls;
use codexec_js::futures_util_lite::BoxFuture;
use serde_json::Value;
use std::path::PathBuf;

/// Captures at or below this size ride the envelope inline; larger ones spill
/// to a file and come back as a `capture_id`.
const INLINE_MAX: usize = 2048;

/// Host calls for one session's JS worker.
pub struct PhimintHostCalls {
    /// Where `obs.emit` spills large values. The Python road's artifact store
    /// uses the same directory (`scope.session_dir().join("captures")` — see
    /// `code_artifacts_dir`), so both roads' captures land in one place.
    captures_dir: PathBuf,
}

impl PhimintHostCalls {
    pub fn new(captures_dir: PathBuf) -> Self {
        Self { captures_dir }
    }
}

impl HostCalls for PhimintHostCalls {
    fn sh_run(&self, cmd: String) -> BoxFuture<'static, Result<Value, String>> {
        Box::pin(async move {
            let out = tokio::process::Command::new("sh")
                .arg("-c")
                .arg(&cmd)
                .output()
                .await
                .map_err(|e| format!("sh.run could not spawn: {e}"))?;
            Ok(serde_json::json!({
                "stdout": String::from_utf8_lossy(&out.stdout),
                "stderr": String::from_utf8_lossy(&out.stderr),
                "code": out.status.code().unwrap_or(-1),
            }))
        })
    }

    fn obs_emit(&self, value: Value, _kind: String) -> BoxFuture<'static, Result<Value, String>> {
        let dir = self.captures_dir.clone();
        Box::pin(async move {
            let text = match &value {
                Value::String(s) => s.clone(),
                other => serde_json::to_string(other).unwrap_or_default(),
            };
            if text.len() <= INLINE_MAX {
                return Ok(serde_json::json!({ "inlined": true, "value": value }));
            }
            tokio::fs::create_dir_all(&dir)
                .await
                .map_err(|e| format!("captures dir {}: {e}", dir.display()))?;
            let id = format!(
                "art_{:x}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            let path = dir.join(format!("{id}.txt"));
            tokio::fs::write(&path, text.as_bytes())
                .await
                .map_err(|e| format!("capture write {}: {e}", path.display()))?;
            Ok(serde_json::json!({
                "capture_id": id,
                "bytes": text.len(),
                "summary": format!("{} bytes stored", text.len()),
            }))
        })
    }

    fn obs_fetch(&self, id: String) -> BoxFuture<'static, Result<String, String>> {
        let dir = self.captures_dir.clone();
        Box::pin(async move {
            let path = dir.join(format!("{id}.txt"));
            tokio::fs::read_to_string(&path)
                .await
                .map_err(|e| format!("obs.fetch({id}) from {}: {e}", path.display()))
        })
    }
}

//! Fetching image bytes: local `file://` reads (fragment-tolerant) and
//! remote `http(s)://` downloads with a hard global timeout. Shared by the
//! single-image and animated-gif paths.

use std::time::Duration;

/// Read the bytes behind `uri`: `file://` reads straight from disk (any
/// `#fragment` — e.g. the `#h=` height hint — is dropped before touching the
/// filesystem), everything else goes through ureq with a global timeout.
/// Status codes ≥ 400 are an error. The timeout value, the error texts and
/// the status check mirror the original two call sites verbatim.
pub(crate) fn fetch_bytes(uri: &str, timeout: Duration) -> Result<Vec<u8>, String> {
    if let Some(path) = uri.strip_prefix("file://") {
        // Drop any #fragment (height hint) before touching the filesystem.
        let clean = path
            .split('#')
            .next()
            .unwrap_or(path)
            .trim_start_matches('/');
        std::fs::read(clean).map_err(|e| format!("read failed: {e}"))
    } else {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .build()
            .into();
        let mut response = agent
            .get(uri)
            .call()
            .map_err(|e| format!("download failed: {e}"))?;
        let status = response.status().as_u16();
        if status >= 400 {
            return Err(format!("download failed: HTTP {status}"));
        }
        let bytes = {
            use std::io::Read as _;
            let mut reader = response.body_mut().as_reader();
            let mut buf = Vec::new();
            reader
                .read_to_end(&mut buf)
                .map_err(|e| format!("read body failed: {e}"))?;
            buf
        };
        Ok(bytes)
    }
}

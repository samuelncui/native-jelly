//! Calls to the set's audio service, `luna://com.webos.service.audio/<method>`, for the audio
//! bypass (`player::bypass`): the `UMI/register`, `tv/setQualityAttribute`, `UMI/connect`,
//! `UMI/disconnect` and `UMI/unregister` sequence LG's own player sends when its pipeline's sound
//! starts and stops. On an LG G6 (webOS 26, release 11.2.0) those methods are in the
//! `default.permission` group (`api-permissions.d/default.permission.api.json`).
//!
//! **Under a name, never anonymously.** `UMI/register` builds a string from the caller's service
//! name, and from a nameless client it aborts the whole audio daemon (`ConnectionManager::_register`
//! throws `std::logic_error`; four restarts of audiod, measured on the G6, 2026-12-14). The app id
//! is already held by the process, so the calls go out under a name in
//! `com.webos.avconnector.*`, the pattern the role file appinstalld generates for a native app
//! allows and lets call `com.webos.service.audio` (`/var/luna-service2-dev/roles.d/<id>.app.json`),
//! and the one LG's own media libraries register in the app's process. If that registration is
//! refused, nothing is called.
//!
//! Blocking, one round trip per call: call it from a worker or the GStreamer streaming thread,
//! never the frame thread.

#[cfg(all(not(feature = "hostsim"), not(any(test, feature = "test-support"))))]
const SERVICE: &str = "luna://com.webos.service.audio/";

/// `Ok` with the reply when the service answered `returnValue: true`; `Err` with its words, or
/// with why nothing was asked, otherwise.
#[cfg_attr(any(feature = "hostsim", feature = "test-support"), allow(dead_code))]
fn parse(reply: &str) -> Result<String, String> {
    let value: serde_json::Value = serde_json::from_str(reply).map_err(|_| format!("unreadable reply {reply:?}"))?;
    if value.get("returnValue").and_then(serde_json::Value::as_bool) == Some(true) {
        return Ok(reply.to_string());
    }
    Err(value.get("errorText").and_then(serde_json::Value::as_str).unwrap_or(reply).to_string())
}

/// A client of the audio service under its own bus name, held until dropped: the service ties a
/// registered pipeline to the client that registered it and removes the pipeline when that client
/// leaves the bus. Registered and dropped around each batch of calls, the stream was connected
/// (`connectStatus: true`) and then gone from `UMI/getStatus` seconds later, with silence at the
/// receiver (an LG G6, webOS 26, 2026-12-14); the caller therefore keeps one session from
/// `UMI/register` to `UMI/unregister`.
#[cfg(any(feature = "hostsim", test, feature = "test-support"))]
pub fn open() -> Result<Box<dyn crate::tv::AudioSession>, String> {
    Err("not a television".into())
}

#[cfg(all(not(feature = "hostsim"), not(any(test, feature = "test-support"))))]
pub fn open() -> Result<Box<dyn crate::tv::AudioSession>, String> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static SEQ: AtomicU32 = AtomicU32::new(0);
    // Unique per session: the previous title's session may still be closing on its worker.
    let name = format!("com.webos.avconnector.nativejelly-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed));
    let registration = super::ls2::register_named(&name).map_err(|e| format!("bus name {name} refused: {e}"))?;
    Ok(Box::new(Session(registration)))
}

#[cfg(all(not(feature = "hostsim"), not(any(test, feature = "test-support"))))]
struct Session(super::ls2::Registration);

// SAFETY: the registration owns its bus handle and glib context; a session is used by one thread at
// a time (the bypass's streaming thread for the connect, then one worker for the removal), and
// luna-service2 handles may move between threads that do not use them concurrently.
#[cfg(all(not(feature = "hostsim"), not(any(test, feature = "test-support"))))]
unsafe impl Send for Session {}

#[cfg(all(not(feature = "hostsim"), not(any(test, feature = "test-support"))))]
impl crate::tv::AudioSession for Session {
    fn calls(&self, calls: &[(&str, &str)]) -> Vec<Result<String, String>> {
        const BUDGET: std::time::Duration = std::time::Duration::from_secs(2);
        calls
            .iter()
            .map(|(method, payload)| {
                let reply = self.0.call(&format!("{SERVICE}{method}"), payload, BUDGET).map_err(|_| format!("{method}: no answer"))?;
                parse(&reply)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn an_answer_is_its_return_value() {
        assert!(parse(r#"{"returnValue":true}"#).is_ok());
        assert_eq!(parse(r#"{"returnValue":false,"errorText":"Invalid pipelineId"}"#), Err("Invalid pipelineId".into()));
        assert!(parse("not json").is_err());
    }
}

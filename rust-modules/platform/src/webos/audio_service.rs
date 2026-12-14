//! One call to the set's audio service, `luna://com.webos.service.audio/<method>`, for the audio
//! bypass (`player::bypass`): the `UMI/register`, `tv/setQualityAttribute`, `UMI/connect`,
//! `UMI/disconnect` and `UMI/unregister` sequence LG's own player sends when its pipeline's sound
//! starts and stops. On an LG G6 (webOS 26, release 11.2.0) those methods are in the
//! `default.permission` group (`api-permissions.d/default.permission.api.json`). Blocking, one
//! round trip per call: call it from a worker or the GStreamer streaming thread, never the frame
//! thread.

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

/// Each `(method, payload)` in order, over one bus registration; one answer per call.
#[cfg(any(feature = "hostsim", test, feature = "test-support"))]
pub fn calls(calls: &[(&str, &str)]) -> Vec<Result<String, String>> {
    calls.iter().map(|_| Err("not a television".into())).collect()
}

#[cfg(all(not(feature = "hostsim"), not(any(test, feature = "test-support"))))]
pub fn calls(calls: &[(&str, &str)]) -> Vec<Result<String, String>> {
    use super::ls2;
    const BUDGET: std::time::Duration = std::time::Duration::from_secs(2);
    let registration = match ls2::register() {
        Ok(registration) => registration,
        Err(e) => return calls.iter().map(|_| Err(format!("bus: {e}"))).collect(),
    };
    calls
        .iter()
        .map(|(method, payload)| {
            let reply = registration
                .call(&format!("{SERVICE}{method}"), payload, BUDGET)
                .map_err(|_| format!("{method}: no answer"))?;
            parse(&reply)
        })
        .collect()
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

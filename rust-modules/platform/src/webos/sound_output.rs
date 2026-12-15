//! The set's sound output, read over `luna://com.webos.service.audio/getSoundOutput` for
//! [`crate::devcaps::sound_output`].
//!
//! The reply (`{"returnValue":true,"soundOutput":"external_arc","lastSoundOutput":"tv_speaker"}`)
//! was seen on an LG C1 (webOS 6) through `luna-send`; the jailed app reaches the same service's
//! `getVolume` there. A refusal is final and quiet, like the volume reader's: one log line, the
//! worker stops, and the output stays unknown, which keeps DTS passthrough off.

use crate::devcaps::sound_output::SoundOutput;

#[cfg(all(not(feature = "hostsim"), not(any(test, feature = "test-support"))))]
const GET_SOUND_OUTPUT: &str = "luna://com.webos.service.audio/getSoundOutput";
/// The TV's digital sound output setting and the eARC state with the receiver's formats, read
/// beside the output for the audio routes' Automatic choice (`devcaps::sound_output::Link`).
#[cfg(all(not(feature = "hostsim"), not(any(test, feature = "test-support"))))]
const GET_SETTINGS: &str = "luna://com.webos.settingsservice/getSystemSettings";
#[cfg(all(not(feature = "hostsim"), not(any(test, feature = "test-support"))))]
const GET_ARC_STATE: &str = "luna://com.webos.service.arccontroller/getARCState";

/// The reply's `soundOutput`, or `None` for a refusal or any other shape.
#[cfg_attr(any(feature = "hostsim", feature = "test-support"), allow(dead_code))]
fn parse(reply: &str) -> Option<SoundOutput> {
    let value: serde_json::Value = serde_json::from_str(reply).ok()?;
    if value.get("returnValue").and_then(serde_json::Value::as_bool) != Some(true) {
        return None;
    }
    value.get("soundOutput").and_then(serde_json::Value::as_str).filter(|s| !s.is_empty()).map(SoundOutput::named)
}

#[cfg(any(feature = "hostsim", test, feature = "test-support"))]
pub fn refresh() {}

#[cfg(all(not(feature = "hostsim"), not(any(test, feature = "test-support"))))]
pub fn refresh() {
    use std::sync::mpsc;
    use std::sync::OnceLock;
    static REQUESTS: OnceLock<Option<mpsc::SyncSender<()>>> = OnceLock::new();
    let requests = REQUESTS.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel(1);
        nj_base::task::spawn("webos sound output", move || serve(rx)).map(|_| tx)
    });
    if let Some(tx) = requests {
        let _ = tx.try_send(());
    }
}

#[cfg(all(not(feature = "hostsim"), not(any(test, feature = "test-support"))))]
fn serve(requests: std::sync::mpsc::Receiver<()>) {
    use super::ls2::{self, Fail};
    const BUDGET: std::time::Duration = std::time::Duration::from_secs(1);
    const LINK_BUDGET: std::time::Duration = std::time::Duration::from_millis(400);

    let registration = match ls2::register() {
        Ok(registration) => registration,
        Err(e) => {
            nj_base::eventlog::log(&format!("sound output: {GET_SOUND_OUTPUT} not asked: {e}"));
            return;
        }
    };
    let mut logged: Option<String> = None;
    let mut logged_link: Option<String> = None;
    while requests.recv().is_ok() {
        let (output, outcome) = match registration.call(GET_SOUND_OUTPUT, "{}", BUDGET) {
            Ok(reply) => match parse(&reply) {
                Some(output) => (output, "answered"),
                None => (SoundOutput::default(), "refused"),
            },
            Err(Fail::Timeout) => (SoundOutput::default(), "timeout"),
            Err(Fail::Setup { stage, .. }) => (SoundOutput::default(), stage),
        };
        let line = format!("{outcome} {}", output.label());
        crate::devcaps::sound_output::publish(output);
        if logged.as_deref() != Some(line.as_str()) {
            nj_base::eventlog::log(&format!("sound output: {GET_SOUND_OUTPUT} {line}"));
            logged = Some(line);
        }
        // Then the link, after the output so its wait is not lengthened; a play start reads the
        // link of the last round, which changes only when the owner rewires or changes a setting.
        let digital = registration
            .call(GET_SETTINGS, r#"{"category":"sound","keys":["soundOutputDigital"]}"#, LINK_BUDGET)
            .ok()
            .and_then(|reply| crate::devcaps::sound_output::parse_digital_output(&reply));
        let arc = registration.call(GET_ARC_STATE, "{}", LINK_BUDGET);
        let (earc, sads) = match &arc {
            Ok(reply) => crate::devcaps::sound_output::parse_arc_state(reply),
            Err(_) => (None, Vec::new()),
        };
        let link = crate::devcaps::sound_output::Link { digital_passthrough: digital, earc, sads };
        let receiver: Vec<String> = link.sads.iter().map(|s| format!("{} {}ch {:#04x}", s.format, s.channels, s.rates)).collect();
        let link_line = format!(
            "digital output pass-through {:?}, eARC {:?}, receiver [{}]{}",
            link.digital_passthrough, link.earc, receiver.join(", "),
            if arc.is_err() { " (getARCState did not answer)" } else { "" }
        );
        crate::devcaps::sound_output::publish_link(link);
        if logged_link.as_deref() != Some(link_line.as_str()) {
            // The raw eARC reply beside the reading, while the fields Kodi reads are confirmed here.
            let raw = arc.as_deref().map(|r| r.chars().take(400).collect::<String>()).unwrap_or_default();
            nj_base::eventlog::log(&format!("sound output: {link_line}; getARCState {raw}"));
            logged_link = Some(link_line);
        }
        if outcome == "refused" {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{parse, SoundOutput};

    #[test]
    fn the_reply_seen_on_the_set_reads_as_its_output() {
        assert_eq!(
            parse(r#"{"returnValue":true,"soundOutput":"external_arc","lastSoundOutput":"tv_speaker"}"#),
            Some(SoundOutput::named("external_arc"))
        );
    }

    #[test]
    fn anything_else_is_no_reading() {
        for reply in [
            "not json",
            "[]",
            r#"{"returnValue":false,"errorText":"Denied method call"}"#,
            r#"{"soundOutput":"external_arc"}"#,
            r#"{"returnValue":true}"#,
            r#"{"returnValue":true,"soundOutput":""}"#,
            r#"{"returnValue":true,"soundOutput":3}"#,
        ] {
            assert_eq!(parse(reply), None, "{reply}");
        }
    }
}

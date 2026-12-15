//! The set's sound output, read over `luna://com.webos.service.audio/getSoundOutput` for
//! [`crate::devcaps::sound_output`].
//!
//! The reply (`{"returnValue":true,"soundOutput":"external_arc","lastSoundOutput":"tv_speaker"}`)
//! was seen on an LG C1 (webOS 6) through `luna-send`; the jailed app reaches the same service's
//! `getVolume` there. A refusal is final and quiet: one log line, and from then on every request is
//! answered at once as unknown (which keeps DTS passthrough off), without asking the bus again.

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

/// Tests read no sound output: nothing is published, so no test moves another's reading.
#[cfg(any(test, feature = "test-support"))]
pub fn refresh() {}

/// The host simulator has no sound output to read: it answers at once, unknown, as a set that cannot
/// be read does, so a play start does not wait out its budget.
#[cfg(all(feature = "hostsim", not(any(test, feature = "test-support"))))]
pub fn refresh() {
    crate::devcaps::sound_output::publish_link(crate::devcaps::sound_output::Link::default());
    crate::devcaps::sound_output::publish(SoundOutput::default());
}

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
    use crate::devcaps::sound_output::{publish, publish_link, Link};
    const BUDGET: std::time::Duration = std::time::Duration::from_secs(1);
    const LINK_BUDGET: std::time::Duration = std::time::Duration::from_millis(400);

    // A set that cannot be read (no bus registration, or `getSoundOutput` refused, which is
    // final) still answers every request at once, unknown, so a play start's `fresh_since` returns
    // straight away instead of waiting out its budget on the main thread.
    let mut registration = match ls2::register() {
        Ok(registration) => Some(registration),
        Err(e) => {
            nj_base::eventlog::log(&format!("sound output: {GET_SOUND_OUTPUT} not asked: {e}"));
            None
        }
    };
    let mut logged: Option<String> = None;
    let mut logged_link: Option<String> = None;
    while requests.recv().is_ok() {
        let Some(bus) = registration.as_ref() else {
            publish_link(Link::default());
            publish(SoundOutput::default());
            continue;
        };
        // The link first, then the output, so one published output (`devcaps::sound_output::seq`)
        // stands for a pair read in the same round: a `fresh_since` that returns has a fresh link
        // beside it, and a page redrawn on it sees both. The cost: the output's answer waits for
        // the two link calls, tens of milliseconds as a rule, up to twice `LINK_BUDGET` at worst;
        // with `getSoundOutput`'s own `BUDGET` on top that can pass a play start's 1.2 s wait, and
        // that start then takes the output as unknown.
        let digital = bus
            .call(GET_SETTINGS, r#"{"category":"sound","keys":["soundOutputDigital"]}"#, LINK_BUDGET)
            .ok()
            .and_then(|reply| crate::devcaps::sound_output::parse_digital_output(&reply));
        let arc = bus.call(GET_ARC_STATE, "{}", LINK_BUDGET);
        let (earc, sads) = match &arc {
            Ok(reply) => crate::devcaps::sound_output::parse_arc_state(reply),
            Err(_) => (None, Vec::new()),
        };
        let link = Link { digital_passthrough: digital, earc, sads };
        let receiver: Vec<String> = link.sads.iter().map(|s| format!("{} {}ch {:#04x}", s.format, s.channels, s.rates)).collect();
        let link_line = format!(
            "digital output pass-through {:?}, eARC {:?}, receiver [{}]{}",
            link.digital_passthrough, link.earc, receiver.join(", "),
            if arc.is_err() { " (getARCState did not answer)" } else { "" }
        );
        publish_link(link);
        if logged_link.as_deref() != Some(link_line.as_str()) {
            // The raw eARC reply beside the reading, while the fields Kodi reads are confirmed here.
            let raw = arc.as_deref().map(|r| r.chars().take(400).collect::<String>()).unwrap_or_default();
            nj_base::eventlog::log(&format!("sound output: {link_line}; getARCState {raw}"));
            logged_link = Some(link_line);
        }
        let (output, outcome) = match bus.call(GET_SOUND_OUTPUT, "{}", BUDGET) {
            Ok(reply) => match parse(&reply) {
                Some(output) => (output, "answered"),
                None => (SoundOutput::default(), "refused"),
            },
            Err(Fail::Timeout) => (SoundOutput::default(), "timeout"),
            Err(Fail::Setup { stage, .. }) => (SoundOutput::default(), stage),
        };
        let line = format!("{outcome} {}", output.label());
        publish(output);
        if logged.as_deref() != Some(line.as_str()) {
            nj_base::eventlog::log(&format!("sound output: {GET_SOUND_OUTPUT} {line}"));
            logged = Some(line);
        }
        if outcome == "refused" {
            nj_base::eventlog::log("sound output: refused; every later request answers unknown at once");
            registration = None;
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

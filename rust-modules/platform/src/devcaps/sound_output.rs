//! Where the television sends its sound, as last read by the port's sound-output reader.
//!
//! The DTS system route (Settings → Audio output, `devcaps::AudioRoute`) feeds a DTS core as IEC 61937 bursts in stereo
//! PCM. A receiver's DTS decoder plays those; the set's own speakers, headphones or a Bluetooth
//! sink would play them as full-scale noise. Nothing counts as a receiver until the set has said so.

use std::sync::Mutex;

/// The set's `soundOutput` value, e.g. `external_arc`, `tv_speaker`, `bt_soundbar`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SoundOutput(Option<String>);

impl SoundOutput {
    pub fn named(output: &str) -> Self {
        Self(Some(output.to_owned()))
    }

    /// HDMI ARC/eARC or optical: the links that carry an IEC 61937 bitstream to an external
    /// decoder (the same two outputs dts_restore_plus passes a DTS core on). webOS names variants
    /// of the ARC output for LG soundbar features (`external_arc_sound_alive` with an LG soundbar
    /// on eARC, `external_arc_sound_mode_sync`, `external_arc_bno`), so the family counts by its
    /// prefix; the mixed `tv_speaker_optical_arc` also plays on the set's speakers and does not.
    pub fn is_receiver(&self) -> bool {
        self.0.as_deref().is_some_and(|s| s.starts_with("external_arc") || s.starts_with("external_optical"))
    }

    /// For the log: the set's own word, or `unknown` before it has answered.
    pub fn label(&self) -> &str {
        self.0.as_deref().unwrap_or("unknown")
    }
}

/// What the set says about its link to a receiver, read beside the output: the TV's own digital
/// sound output setting (`getSystemSettings`, `soundOutputDigital`) and the eARC state with the
/// receiver's audio formats (`getARCState`: `arcActivation`, `advancedEarcCapability`, as Kodi's
/// xbmc/xbmc#30556 reads them). Read, never probed; `None` / empty is unknown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Link {
    /// The TV's digital sound output is Pass Through.
    pub digital_passthrough: Option<bool>,
    /// The link runs as eARC (not plain ARC).
    pub earc: Option<bool>,
    /// The receiver's formats as the set names them (`TrueHD`, `DTSHD_MA`, `DTS`, `DD`, `DD+`, `PCM`).
    pub formats: Vec<String>,
    /// The most PCM channels the receiver takes, 0 when unknown.
    pub pcm_channels: u8,
    /// The highest PCM sample rate it takes, in Hz, 0 when unknown.
    pub pcm_rate: u32,
}

impl Link {
    /// The receiver names `format` among its formats.
    pub fn has(&self, format: &str) -> bool {
        self.formats.iter().any(|f| f == format)
    }

    /// The receiver takes `channels` of PCM at `rate` (as far as its PCM entry says).
    pub fn takes_pcm(&self, channels: u32, rate: u32) -> bool {
        self.has("PCM") && u32::from(self.pcm_channels) >= channels && self.pcm_rate >= rate
    }
}

/// `soundOutputDigital` out of a `getSystemSettings` reply: `Some(true)` for Pass Through.
pub fn parse_digital_output(reply: &str) -> Option<bool> {
    let value: serde_json::Value = serde_json::from_str(reply).ok()?;
    let setting = value.pointer("/settings/soundOutputDigital")?.as_str()?;
    Some(setting.eq_ignore_ascii_case("passThrough"))
}

/// The eARC state out of a `getARCState` reply: whether the link runs as eARC, the receiver's
/// formats, and its PCM ceiling from the PCM entry's short audio descriptor (`hexSAD`: channels
/// minus one in bits 16-18, the rate bits in 8-14 for 32, 44.1, 48, 88.2, 96, 176.4, 192 kHz).
pub fn parse_arc_state(reply: &str) -> (Option<bool>, Vec<String>, u8, u32) {
    const RATES: [u32; 7] = [32_000, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000];
    let Ok(value) = serde_json::from_str::<serde_json::Value>(reply) else { return (None, Vec::new(), 0, 0) };
    let earc = value.get("arcActivation").and_then(serde_json::Value::as_str).map(|a| a == "eARC");
    let mut formats = Vec::new();
    let (mut channels, mut rate) = (0u8, 0u32);
    for sad in value.get("advancedEarcCapability").and_then(serde_json::Value::as_array).into_iter().flatten() {
        let Some(kind) = sad.get("audioCodingType").and_then(serde_json::Value::as_str) else { continue };
        if !formats.iter().any(|f: &String| f == kind) {
            formats.push(kind.to_owned());
        }
        if kind == "PCM" {
            let hex = sad.get("hexSAD").and_then(serde_json::Value::as_str).unwrap_or("");
            if let Ok(word) = u32::from_str_radix(hex.trim_start_matches("0x"), 16) {
                channels = channels.max(((word >> 16) & 7) as u8 + 1);
                let bits = (word >> 8) & 0x7f;
                if let Some(top) = (0..RATES.len()).rev().find(|i| bits & (1 << i) != 0) {
                    rate = rate.max(RATES[top]);
                }
            }
        }
    }
    (earc, formats, channels, rate)
}

static LINK: Mutex<Link> = Mutex::new(Link { digital_passthrough: None, earc: None, formats: Vec::new(), pcm_channels: 0, pcm_rate: 0 });

/// The link as last read, beside [`latest`]. Performs no bus call.
pub fn link() -> Link {
    LINK.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The reader's latest link reading, published before its output so a [`fresh_since`] caller sees
/// both from the same round.
pub fn publish_link(link: Link) {
    *LINK.lock().unwrap_or_else(|e| e.into_inner()) = link;
}

static LATEST: Mutex<SoundOutput> = Mutex::new(SoundOutput(None));
/// How many answers [`publish`] has taken, so a caller can tell a reading made after its ask from
/// one left over from before it.
static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

/// The last answer. Performs no bus call.
pub fn latest() -> SoundOutput {
    LATEST.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The reader's latest answer; an unknown output withdraws a value that can no longer be vouched for.
pub fn publish(output: SoundOutput) {
    *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = output;
    SEQ.fetch_add(1, std::sync::atomic::Ordering::Release);
}

/// The count of answers so far; pass it to [`fresh_since`] after asking with [`refresh`].
pub fn seq() -> u64 {
    SEQ.load(std::sync::atomic::Ordering::Acquire)
}

/// The first answer published after `asked` (a [`seq`] taken before the [`refresh`]), waiting at
/// most `wait`. Unknown when none arrives in time: the owner may have moved the sound from a
/// receiver to the set's speakers since the last reading, and there a DTS burst is full-scale noise.
pub fn fresh_since(asked: u64, wait: std::time::Duration) -> SoundOutput {
    let deadline = std::time::Instant::now() + wait;
    loop {
        if seq() > asked {
            return latest();
        }
        let now = std::time::Instant::now();
        if now >= deadline {
            return SoundOutput::default();
        }
        std::thread::sleep((deadline - now).min(std::time::Duration::from_millis(10)));
    }
}

/// Ask for a fresh reading without waiting for it: the next [`latest`] sees it once the set has
/// answered. Off-device this does nothing.
pub fn refresh() {
    crate::tv::refresh_sound_output();
}

#[cfg(test)]
mod tests {
    use super::SoundOutput;

    #[test]
    fn every_arc_and_optical_variant_the_c1_reports_counts_as_a_receiver() {
        // The values webOS 6.5.3's audio daemon names on an LG C1 (strings of its libraries,
        // 2026-11-28); `external_arc_sound_alive` is what `getSoundOutput` answered with an LG
        // soundbar on eARC. `tv_speaker_optical_arc` also plays on the set's own speakers.
        for receiver in ["external_arc", "external_arc_sound_alive", "external_arc_sound_mode_sync", "external_arc_bno",
            "external_optical"] {
            assert!(SoundOutput::named(receiver).is_receiver(), "{receiver}");
        }
        for speakers in ["tv_speaker_optical_arc", "tv_speakerbar", "builtin_soundbar", "wisa_speaker", "lineout"] {
            assert!(!SoundOutput::named(speakers).is_receiver(), "{speakers}");
        }
    }

    #[test]
    fn the_digital_output_and_the_earc_state_read_as_kodi_reads_them() {
        assert_eq!(super::parse_digital_output(r#"{"returnValue":true,"settings":{"soundOutputDigital":"passThrough"}}"#), Some(true));
        assert_eq!(super::parse_digital_output(r#"{"returnValue":true,"settings":{"soundOutputDigital":"auto"}}"#), Some(false));
        assert_eq!(super::parse_digital_output(r#"{"returnValue":false}"#), None);
        // A PCM SAD of 0x077f07: 8 channels (7 + 1), every rate up to 192 kHz.
        let reply = r#"{"arcActivation":"eARC","advancedEarcCapability":[
            {"audioCodingType":"PCM","hexSAD":"0x077f07"},{"audioCodingType":"TrueHD","hexSAD":"0x0f0700"},
            {"audioCodingType":"DTSHD_MA","hexSAD":"0x0b0700"},{"audioCodingType":"DTS","hexSAD":"0x0b0700"}]}"#;
        let (earc, formats, channels, rate) = super::parse_arc_state(reply);
        assert_eq!((earc, channels, rate), (Some(true), 8, 192_000));
        assert_eq!(formats, vec!["PCM", "TrueHD", "DTSHD_MA", "DTS"]);
        let link = super::Link { formats, pcm_channels: channels, pcm_rate: rate, ..Default::default() };
        assert!(link.has("TrueHD") && link.takes_pcm(8, 96_000) && !link.has("DD+"));
        assert_eq!(super::parse_arc_state(r#"{"arcActivation":"ARC"}"#).0, Some(false));
        assert_eq!(super::parse_arc_state("not json"), (None, Vec::new(), 0, 0));
    }

    #[test]
    fn a_reading_counts_only_once_it_is_newer_than_the_ask() {
        let _g = super::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        super::publish(SoundOutput::named("external_arc"));
        let asked = super::seq();
        let started = std::time::Instant::now();
        assert_eq!(super::fresh_since(asked, std::time::Duration::from_millis(60)), SoundOutput::default(),
            "a reading from before the ask is not vouched for: unknown keeps passthrough off");
        assert!(started.elapsed() >= std::time::Duration::from_millis(60));
        let t = std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            super::publish(SoundOutput::named("tv_speaker"));
        });
        assert_eq!(super::fresh_since(asked, std::time::Duration::from_secs(5)), SoundOutput::named("tv_speaker"));
        t.join().unwrap();
    }

    #[test]
    fn only_arc_and_optical_count_as_a_receiver() {
        assert!(SoundOutput::named("external_arc").is_receiver());
        assert!(SoundOutput::named("external_optical").is_receiver());
        for other in ["tv_speaker", "headphone", "bt_soundbar", "tv_external_speaker", ""] {
            assert!(!SoundOutput::named(other).is_receiver(), "{other}");
        }
        assert!(!SoundOutput::default().is_receiver());
        assert_eq!(SoundOutput::default().label(), "unknown");
    }
}

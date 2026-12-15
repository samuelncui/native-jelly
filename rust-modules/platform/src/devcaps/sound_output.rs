//! Where the television sends its sound, as last read by the port's sound-output reader.
//!
//! The DTS Passthrough route (Settings → Advanced audio, `devcaps::AudioRoute`) feeds a DTS core as IEC 61937 bursts in stereo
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

    /// Has the set answered at all? Before it has, the output is unknown, not "no receiver".
    pub fn is_known(&self) -> bool {
        self.0.is_some()
    }

    /// For the log: the set's own word, or `unknown` before it has answered.
    pub fn label(&self) -> &str {
        self.0.as_deref().unwrap_or("unknown")
    }
}

/// One short audio descriptor of the receiver, as `getARCState` lists it (`advancedEarcCapability`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sad {
    /// The set's name for the format (`PCM`, `MAT2PCM`, `DTSHD_MA`, `DTS`, `DD+`, `DD`, ...).
    pub format: String,
    /// The most channels the entry takes.
    pub channels: u8,
    /// The rate bits of the descriptor's second byte: bit 0 is 32 kHz up to bit 6 for 192 kHz ([`SAD_RATES`]).
    pub rates: u8,
}

/// The sample rates of a descriptor's rate bits, bit 0 first.
pub const SAD_RATES: [u32; 7] = [32_000, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000];

/// What the set says about its link to a receiver, read beside the output: the TV's own digital
/// sound output setting (`getSystemSettings`, `soundOutputDigital`) and the eARC state with the
/// receiver's descriptors (`getARCState`: `arcActivation`, `advancedEarcCapability`, as Kodi's
/// xbmc/xbmc#30556 reads them). Read, never probed; `None` / empty is unknown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Link {
    /// The TV's digital sound output is Pass Through.
    pub digital_passthrough: Option<bool>,
    /// The link runs as eARC (not plain ARC).
    pub earc: Option<bool>,
    /// The receiver's descriptors, every entry as listed.
    pub sads: Vec<Sad>,
}

impl Link {
    /// The rate bits the receiver declares for `format` (a name the set uses, see [`sad_names`])
    /// with at least `channels` channels: the union over its entries. 0 when it declares none.
    pub fn rates(&self, format: &str, channels: u32) -> u8 {
        self.sads.iter().filter(|s| s.format == format && u32::from(s.channels) >= channels).fold(0, |bits, s| bits | s.rates)
    }

    /// The most channels the receiver declares for `format`, 0 when it lists no such entry.
    pub fn channels(&self, format: &str) -> u8 {
        self.sads.iter().filter(|s| s.format == format).map(|s| s.channels).max().unwrap_or(0)
    }

    /// The receiver declares `format` (any of its names) with `channels` at `rate`.
    pub fn declares(&self, names: &[&str], channels: u32, rate: u32) -> bool {
        let Some(bit) = SAD_RATES.iter().position(|r| *r == rate) else { return false };
        names.iter().any(|n| self.rates(n, channels) & (1 << bit) != 0)
    }
}

/// The set's descriptor names for a stream codec (the one place that maps them); a codec with no
/// entry here counts as one the receiver does not take.
pub fn sad_names(codec: &str) -> &'static [&'static str] {
    match codec {
        "truehd" => &["MAT2PCM", "TrueHD"],
        "dtshd_ma" => &["DTSHD_MA"],
        "dtsx" => &["DTSX_P1"],
        "dts" => &["DTS"],
        "eac3" => &["DD+"],
        "ac3" => &["DD"],
        "pcm" => &["PCM"],
        _ => &[],
    }
}

/// `soundOutputDigital` out of a `getSystemSettings` reply: `Some(true)` for Pass Through.
pub fn parse_digital_output(reply: &str) -> Option<bool> {
    let value: serde_json::Value = serde_json::from_str(reply).ok()?;
    let setting = value.pointer("/settings/soundOutputDigital")?.as_str()?;
    Some(setting.eq_ignore_ascii_case("passThrough"))
}

/// The eARC state out of a `getARCState` reply: whether the link runs as eARC, and every
/// descriptor (`hexSAD`, three bytes: channels minus one in bits 16-18, the rate bits in 8-14).
pub fn parse_arc_state(reply: &str) -> (Option<bool>, Vec<Sad>) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(reply) else { return (None, Vec::new()) };
    let earc = value.get("arcActivation").and_then(serde_json::Value::as_str).map(|a| a == "eARC");
    let mut sads = Vec::new();
    for sad in value.get("advancedEarcCapability").and_then(serde_json::Value::as_array).into_iter().flatten() {
        let Some(format) = sad.get("audioCodingType").and_then(serde_json::Value::as_str) else { continue };
        let hex = sad.get("hexSAD").and_then(serde_json::Value::as_str).unwrap_or("");
        let Ok(word) = u32::from_str_radix(hex.trim_start_matches("0x"), 16) else { continue };
        sads.push(Sad { format: format.to_owned(), channels: ((word >> 16) & 7) as u8 + 1, rates: ((word >> 8) & 0x7f) as u8 });
    }
    (earc, sads)
}

static LINK: Mutex<Link> = Mutex::new(Link { digital_passthrough: None, earc: None, sads: Vec::new() });

/// The link as last read, beside [`latest`]. Performs no bus call.
pub fn link() -> Link {
    LINK.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The reader's latest link reading, published before the output of the same round ([`publish`]),
/// so the output's answer stands for the pair: a [`fresh_since`] caller and a page redrawn on it
/// see a link read in that round.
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
/// A page that shows it (Settings → Advanced audio) is drawn again: an answer usually lands after
/// the page has opened, and a settled page draws only when asked (`nj_machine::idle`). The round's
/// link is already in ([`publish_link`]), so this one ask covers both.
pub fn publish(output: SoundOutput) {
    *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = output;
    SEQ.fetch_add(1, std::sync::atomic::Ordering::Release);
    nj_machine::idle::invalidate();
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
        // The S80TR on plain ARC, as logged.
        let arc = r#"{"lgHarmonyDevice":true,"arcActivation":"ARC","advancedEarcCapability":[
            {"audioCodingType":"DD+","maxChannelNumber":8,"hexSAD":"570603"},{"audioCodingType":"DD","maxChannelNumber":6,"hexSAD":"150750"},
            {"audioCodingType":"PCM","maxChannelNumber":2,"hexSAD":"097f07"}]}"#;
        let (earc, sads) = super::parse_arc_state(arc);
        assert_eq!(earc, Some(false));
        let link = super::Link { sads, ..Default::default() };
        assert_eq!((link.channels("PCM"), link.rates("PCM", 2), link.rates("PCM", 6)), (2, 0x7f, 0));
        assert_eq!((link.channels("DD+"), link.rates("DD+", 6)), (8, 0x06));
        assert!(link.declares(&["DD"], 6, 32_000) && !link.declares(&["MAT2PCM", "TrueHD"], 2, 48_000));
        // The S80TR on eARC: the logged entries (the log cuts the reply), and the rest rebuilt
        // from the rates and channels decoded from the full reply.
        let earc_reply = r#"{"arcActivation":"eARC","advancedEarcCapability":[
            {"audioCodingType":"AAC","hexSAD":"350750"},{"audioCodingType":"DTSHD_MA","hexSAD":"5f7e01"},
            {"audioCodingType":"DTSX_P1","hexSAD":"5f7e03"},{"audioCodingType":"DTS","hexSAD":"3d1e00"},
            {"audioCodingType":"PCM","hexSAD":"0x0f7f07"},{"audioCodingType":"DD","hexSAD":"150750"},
            {"audioCodingType":"DD+","hexSAD":"570403"},{"audioCodingType":"MAT2PCM","hexSAD":"7f7e01"},
            {"audioCodingType":"Bad","hexSAD":"zz"}]}"#;
        let (earc, sads) = super::parse_arc_state(earc_reply);
        assert_eq!((earc, sads.len()), (Some(true), 8));
        let link = super::Link { sads, ..Default::default() };
        let truehd = super::sad_names("truehd");
        assert!(link.declares(truehd, 8, 48_000) && link.declares(truehd, 8, 192_000) && !link.declares(truehd, 8, 32_000));
        assert!(link.declares(super::sad_names("dts"), 6, 48_000) && !link.declares(super::sad_names("dts"), 6, 32_000));
        assert!(link.declares(&["PCM"], 8, 96_000) && !link.declares(&["PCM"], 8, 50_000));
        assert!(super::sad_names("flac").is_empty());
        // A receiver with two PCM entries: stereo up to 192 kHz, eight channels up to 96 kHz.
        let two = r#"{"arcActivation":"eARC","advancedEarcCapability":[
            {"audioCodingType":"PCM","hexSAD":"097f07"},{"audioCodingType":"PCM","hexSAD":"0f1f07"}]}"#;
        let link = super::Link { sads: super::parse_arc_state(two).1, ..Default::default() };
        assert_eq!((link.channels("PCM"), link.rates("PCM", 2), link.rates("PCM", 6)), (8, 0x7f, 0x1f));
        assert_eq!(super::parse_arc_state(r#"{"arcActivation":"ARC"}"#).0, Some(false));
        assert_eq!(super::parse_arc_state("not json"), (None, Vec::new()));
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

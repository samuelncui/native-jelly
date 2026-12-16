//! The PCM and encoder rates and channels a route's audio goes out with, fitted to where the set
//! sends its sound and to the receiver's descriptors: what Settings → Advanced audio's routes
//! deliver on this output. `devcaps` says what the TV can do ([`nj_platform::devcaps::unmet`]);
//! this module chooses what a route sends there.

use nj_platform::devcaps::{rates_of, sound_output, AudioRoute};

/// The output and track facts PCM's channels and rate are fitted to ([`gst_lpcm`], [`tv_pcm`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct OutputFacts {
    /// Where the set sends its sound (`sound_output::latest`).
    pub(crate) output: sound_output::SoundOutput,
    /// Its link to the receiver: the receiver's descriptors.
    pub(crate) link: sound_output::Link,
    /// The track's channels, 0 when unknown.
    pub(crate) channels: u32,
    /// The track's sample rate in Hz, 0 when unknown.
    pub(crate) rate: u32,
    /// The rates more than two channels go out at over eARC ([`nj_platform::devcaps::earc_rates`]).
    pub(crate) earc_rates: Vec<u32>,
}

/// A route with what it delivers: channels, and the sample rate in Hz (0 when unknown).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pick {
    pub(crate) route: AudioRoute,
    pub(crate) channels: u32,
    pub(crate) rate: u32,
}

/// PCM handed to the TV's decoder for `f`'s track: on the set's own speakers (`tv_speaker*`, WOW
/// Orchestra included) the track's channels fitted to 2, 6 or 8; to a receiver as many of those as
/// its PCM descriptors take (a downmix when fewer); elsewhere stereo. The rate fitted to the 32,
/// 44.1 and 48 kHz LG's PCM input names (`setPCMinfo` takes no other; higher rates resampled to
/// 48 kHz); 0 while unknown.
pub(crate) fn tv_pcm(f: &OutputFacts) -> Pick {
    let output = f.output.label();
    let channels = if output.starts_with("tv_speaker") {
        pcm_channels(f.channels).unwrap_or(2)
    } else if output.starts_with("external_arc") {
        fit(f.channels.max(1), &receiver_pcm_tiers(&f.link)).unwrap_or(2)
    } else {
        2
    };
    Pick { route: AudioRoute::TvPcm, channels, rate: ac3_rate(f.rate) }
}

/// Which of 2, 6 and 8 channels a receiver's PCM descriptors take (stereo for one with none).
fn receiver_pcm_tiers(link: &sound_output::Link) -> Vec<u32> {
    let most = match link.channels("PCM") { 0 => BASIC_PCM.0, most => most };
    [2, 6, 8].into_iter().filter(|c| *c <= u32::from(most)).collect()
}

/// The channels PCM goes out with: the track's when 2, 6 or 8, else the next of those up (the
/// missing channels silent, a mono track on both sides). `None` for an unknown or wider track.
pub(crate) fn pcm_channels(channels: u32) -> Option<u32> {
    if channels == 0 || channels > 8 {
        return None;
    }
    fit(channels, &[2, 6, 8])
}

/// PCM via GStreamer (GStreamer on the PCM row) for `f`'s track, as far as the output takes it: the track's rate on the set's
/// own mix (`tv_speaker*`, WOW Orchestra included; the set converts it); to an `external_arc`
/// receiver, the channels fitted to the 2, 6 or 8 its PCM descriptors take (a downmix when that is
/// fewer than the track's) and the rate to what they declare for that many (a receiver with none
/// takes stereo at 32, 44.1 and 48 kHz) and, past stereo, to the eARC rates. `None` elsewhere, or
/// for an unknown rate there.
pub(crate) fn gst_lpcm(f: &OutputFacts) -> Option<Pick> {
    let channels = pcm_channels(f.channels)?;
    let output = f.output.label();
    if output.starts_with("tv_speaker") {
        return Some(Pick { route: AudioRoute::GstLpcm, channels, rate: f.rate });
    }
    if !output.starts_with("external_arc") || f.rate == 0 {
        return None;
    }
    let tiers = receiver_pcm_tiers(&f.link);
    let rates = |channels: u32| rates_of(if f.link.channels("PCM") == 0 { BASIC_PCM.1 } else { f.link.rates("PCM", channels) });
    let mut channels = fit(f.channels, &tiers)?;
    let mut set = rates(channels);
    if channels > 2 {
        set.retain(|r| f.earc_rates.contains(r));
        // No multichannel rate left (none ticked): no multichannel over eARC, so stereo.
        if set.is_empty() {
            channels = 2;
            set = rates(2);
        }
    }
    let rate = fit(f.rate, &set)?;
    Some(Pick { route: AudioRoute::GstLpcm, channels, rate })
}

/// The rates a DTS core goes out at over the Passthrough route: the IEC 61937 bursts ride LG's stereo
/// PCM input at the core's own rate, and libpf declares only these of the core's rates.
pub(crate) const SYSTEM_DTS_RATES: [u32; 3] = [32_000, 44_100, 48_000];

/// The rate the Passthrough route's PCM carrier is declared at, and the one core rate its bursts are
/// built for: the track's own when the route takes it, else 48 kHz (an unknown track's usual).
pub(crate) fn system_dts_rate(track_rate: u32) -> u32 {
    if SYSTEM_DTS_RATES.contains(&track_rate) { track_rate } else { 48_000 }
}

/// The rates the AC-3 encoder takes.
pub(crate) const AC3_RATES: [u32; 3] = [32_000, 44_100, 48_000];

/// The rate the AC-3 encoder runs at for a track at `rate` Hz: [`fit`] to [`AC3_RATES`] (0 stays 0).
pub(crate) fn ac3_rate(rate: u32) -> u32 {
    if rate == 0 { 0 } else { fit(rate, &AC3_RATES).unwrap_or(48_000) }
}

/// A receiver with no PCM descriptor takes this much (CTA-861: every HDMI sink must): stereo at
/// 32, 44.1 and 48 kHz, as rate bits.
const BASIC_PCM: (u8, u8) = (2, 0b111);

/// `value` fitted to `set`: itself when in it, else the next higher entry, else the highest.
/// `None` for an empty set.
pub(crate) fn fit(value: u32, set: &[u32]) -> Option<u32> {
    if set.contains(&value) {
        return Some(value);
    }
    set.iter().copied().filter(|v| *v > value).min().or_else(|| set.iter().copied().max())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nj_platform::devcaps::EARC_RATES_DEFAULT;

    #[test]
    fn the_system_route_declares_the_tracks_own_rate_where_libpf_names_it() {
        for (track, want) in [(44_100, 44_100), (32_000, 32_000), (48_000, 48_000), (96_000, 48_000), (0, 48_000)] {
            assert_eq!(system_dts_rate(track), want, "{track}");
        }
    }

    #[test]
    fn pcm_goes_out_with_two_six_or_eight_channels() {
        for (track, want) in [(1, Some(2)), (2, Some(2)), (3, Some(6)), (5, Some(6)), (6, Some(6)), (7, Some(8)), (8, Some(8)), (0, None), (9, None)] {
            assert_eq!(pcm_channels(track), want, "{track}");
        }
    }

    #[test]
    fn fit_keeps_a_value_in_the_set_and_else_takes_the_next_step_up() {
        let rates = [48_000, 96_000, 192_000];
        for (value, want) in [(48_000, Some(48_000)), (44_100, Some(48_000)), (176_400, Some(192_000)), (384_000, Some(192_000))] {
            assert_eq!(fit(value, &rates), want, "{value}");
        }
        assert_eq!(fit(192_000, &[48_000]), Some(48_000), "above the top: the top");
        assert_eq!(fit(48_000, &[]), None);
    }

    /// The S80TR's descriptors on eARC and on plain ARC, as `getARCState` lists them (`hexSAD`: the
    /// channels minus one in bits 16-18, the rate bits in 8-14).
    fn s80tr(earc: bool) -> sound_output::Link {
        let sads: &[(&str, u32)] = if earc {
            &[("AAC", 0x350750), ("DTSHD_MA", 0x5f7e01), ("DTSX_P1", 0x5f7e03), ("DTS", 0x3d1e00), ("PCM", 0x0f7f07),
              ("DD", 0x150750), ("DD+", 0x570403), ("MAT2PCM", 0x7f7e01)]
        } else {
            &[("DD+", 0x570603), ("DD", 0x150750), ("PCM", 0x097f07)]
        };
        let sads = sads.iter().map(|(format, word)| sound_output::Sad {
            format: (*format).to_owned(), channels: ((word >> 16) & 7) as u8 + 1, rates: ((word >> 8) & 0x7f) as u8 }).collect();
        sound_output::Link { digital_passthrough: Some(true), earc: Some(earc), sads }
    }

    fn facts(output: &str, link: &sound_output::Link, channels: u32, rate: u32) -> OutputFacts {
        OutputFacts { output: sound_output::SoundOutput::named(output), link: link.clone(), channels, rate, earc_rates: EARC_RATES_DEFAULT.to_vec() }
    }

    #[test]
    fn pcm_is_fitted_to_where_it_goes() {
        use AudioRoute::*;
        let (earc, arc) = (s80tr(true), s80tr(false));
        let no_pcm = sound_output::Link { sads: earc.sads.iter().filter(|s| s.format != "PCM").cloned().collect(), ..earc.clone() };
        let (bar, wow, spk, opt) = ("external_arc_sound_mode_sync", "tv_speaker_external_arc", "tv_speaker", "external_optical");
        // GStreamer: the receiver's PCM descriptors, past stereo the ticked eARC rates; the set's own
        // mix at the track's rate.
        #[rustfmt::skip]
        let gst: &[(&str, &str, &sound_output::Link, u32, u32, Option<(u32, u32)>)] = &[
            ("5.1 44.1 kHz, eARC: to 48",        bar, &earc, 6, 44_100, Some((6, 48_000))),
            ("5.1 88.2 kHz, eARC: to 96",        bar, &earc, 6, 88_200, Some((6, 96_000))),
            ("7.1 176.4 kHz, eARC: to 192",      bar, &earc, 8, 176_400, Some((8, 192_000))),
            ("2.0 44.1 kHz, eARC: as it is",     bar, &earc, 2, 44_100, Some((2, 44_100))),
            ("5.1 96 kHz, plain ARC: stereo",    bar, &arc, 6, 96_000, Some((2, 96_000))),
            ("2.1, eARC: padded to 5.1",         bar, &earc, 3, 48_000, Some((6, 48_000))),
            ("mono, speakers: both sides",       spk, &earc, 1, 48_000, Some((2, 48_000))),
            ("7.1 176.4 kHz, WOW: as it is",     wow, &earc, 8, 176_400, Some((8, 176_400))),
            ("2.0 96 kHz, no PCM entry: to 48",  bar, &no_pcm, 2, 96_000, Some((2, 48_000))),
            ("optical: not this route's",        opt, &earc, 2, 48_000, None),
            ("unknown rate to a receiver",       bar, &earc, 6, 0, None),
        ];
        for (case, output, link, channels, rate, want) in gst {
            let got = gst_lpcm(&facts(output, link, *channels, *rate)).map(|p| (p.channels, p.rate));
            assert_eq!(got, *want, "{case}");
        }
        let none = OutputFacts { earc_rates: Vec::new(), ..facts(bar, &earc, 6, 44_100) };
        assert_eq!(gst_lpcm(&none).map(|p| (p.channels, p.rate)), Some((2, 44_100)), "nothing ticked: no multichannel over eARC, so stereo");
        assert_eq!(gst_lpcm(&OutputFacts { channels: 2, ..none }).map(|p| p.rate), Some(44_100), "stereo never asks the eARC rates");
        // System: the TV's decoder at 32, 44.1 or 48 kHz; the track's channels on the speakers, the
        // receiver's PCM channels on a receiver, stereo elsewhere.
        #[rustfmt::skip]
        let tv: &[(&str, &str, &sound_output::Link, u32, u32, (u32, u32))] = &[
            ("5.1 96 kHz, speakers",   spk, &earc, 6, 96_000, (6, 48_000)),
            ("2.1 44.1 kHz, speakers", spk, &earc, 3, 44_100, (6, 44_100)),
            ("7.1 48 kHz, eARC",       bar, &earc, 8, 48_000, (8, 48_000)),
            ("7.1 32 kHz, plain ARC",  bar, &arc, 8, 32_000, (2, 32_000)),
            ("mono 22.05 kHz, WOW",    wow, &earc, 1, 22_050, (2, 32_000)),
            ("5.1, optical",           opt, &earc, 6, 48_000, (2, 48_000)),
        ];
        for (case, output, link, channels, rate, want) in tv {
            let got = tv_pcm(&facts(output, link, *channels, *rate));
            assert_eq!((got.route, got.channels, got.rate), (TvPcm, want.0, want.1), "{case}");
        }
    }

    #[test]
    fn the_encoders_take_the_rate_fitted_to_theirs() {
        for (track, want) in [(96_000, 48_000), (176_400, 48_000), (44_100, 44_100), (22_050, 32_000), (0, 0)] {
            assert_eq!(ac3_rate(track), want, "{track}");
        }
    }
}

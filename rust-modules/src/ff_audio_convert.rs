//! Audio the television cannot decode — TrueHD, FLAC, ALAC, Vorbis, LPCM — decoded here with the
//! bundled libavcodec and re-encoded to AC-3, which every webOS decoder plays. A track in one of
//! those formats (`devcaps::CONVERTED_AUDIO_CODECS`) then direct-plays: the server sends the file's
//! own bytes and converts nothing. The idea is SchulzCode/WebOS-Jellyfin-Native's (0BSD).
//!
//! **Output.** Mono, stereo or 5.1 AC-3 at the source's own rate (AC-3 takes 48, 44.1 and 32 kHz
//! only; any other rate is refused): 640 kb/s for 5.1, 256 kb/s for stereo, 192 kb/s for mono; or
//! E-AC-3 when the route asks for it ([`EAC3_OUT`], [`eac3_bitrate`]), at the same rates. 7.1
//! folds into 5.1 (each back channel joins its side channel at -3 dB). Measured on the webOS
//! 6.5.3 set, 2026-11-17: TrueHD 7.1 -> AC-3 5.1 costs ~14 % of one Cortex-A55 core, FLAC 5.1
//! ~4 %, at 10x and 32x real time.
//!
//! **Refusal is a route decision, not a silence.** A track this module cannot open (an unsupported
//! rate or channel layout, no decoder) is refused before the first audio access unit, through the
//! same `Shared::native_audio_header_refused` door an unfeedable Opus header uses: the open
//! recovery converts that audio on the server instead (`route::open_recovery`).
//!
//! **Timing.** Output time is counted in samples from an anchor: the first decoded audio after an
//! open or a seek takes its packet's timestamp, and every AC-3 frame after it is
//! `anchor + samples emitted / rate`. A packet that lands more than [`REANCHOR_NS`] away from that
//! count (a gap or overlap in the source) re-anchors on it and drops the partial frame in hand.
//!
//! The mixing, sample conversion and framing below are pure and host-tested; only [`Converter`]
//! touches FFmpeg.
use super::*;

/// The source rates AC-3 can carry.
const AC3_RATES: [i32; 3] = [48_000, 44_100, 32_000];

/// The next converter this process opens decodes to PCM for the audio bypass instead of encoding
/// AC-3 (`player::bypass`, multichannel PCM through the app's own LG audiosink): set by the engine
/// before the demuxer opens the track, for one playback.
pub(crate) static PCM_OUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The PCM the converter opened in that mode gives: rate (Hz) and channels, 0 before one opened.
pub(crate) static PCM_RATE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub(crate) static PCM_CHANNELS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The next converter this process opens encodes E-AC-3 instead of AC-3 (Settings → Audio output's
/// *Convert to E-AC-3*, and Automatic under WOW Orchestra): set by the engine before the demuxer
/// opens the track, for one playback.
pub(crate) static EAC3_OUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The next converter this process opens gives the TV stereo PCM in LG's standard input (2
/// channels, S16, 48 kHz; the shape `player::engine` declares as `PCM`) instead of encoding:
/// Settings → Audio output's *Stereo LPCM*, and Automatic for a mono or stereo LPCM track on the
/// TV's own speakers or under WOW Orchestra. Set by the engine before the demuxer opens the track.
pub(crate) static STEREO_OUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// EXPERIMENT (`tv_pcm` route): decoded PCM to Starfish at its own channels, rate and width.
pub(crate) static TV_PCM_OUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The track's channels as the route knows them, for `tv_pcm`'s Load declaration (0 unknown).
pub(crate) static TV_PCM_CHANNELS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// EXPERIMENT switches, from `/tmp/nativejelly-passthrough` (`pcm_rate=`, `pcm_pad=1`,
/// `tv_pcm_bits=`, `tv_pcm_ch=`, `tv_pcm_rate=`) and `/tmp/nativejelly-tvpcm-info` (a whole
/// `pcmInfo` JSON object), set at boot.
#[derive(Clone, Debug, Default)]
pub(crate) struct PcmExp {
    /// Resample LPCM via GStreamer and tv_pcm to this rate first (0: as it is).
    pub rate: u32,
    /// Pad 1, 3, 4, 5 and 7 channels to 2, 6 or 8 by position, for LPCM via GStreamer and tv_pcm.
    pub pad: bool,
    /// tv_pcm sample width: 16, 24 or 32 (0: 16).
    pub tv_bits: u32,
    /// tv_pcm folds to stereo.
    pub tv_stereo: bool,
    /// tv_pcm's declared rate in Hz (0: `rate`, else 48000).
    pub tv_rate: u32,
    /// tv_pcm's `pcmInfo`, verbatim, replacing the built one.
    pub tv_info: Option<String>,
}
pub(crate) static EXP: std::sync::Mutex<Option<PcmExp>> = std::sync::Mutex::new(None);

pub(crate) fn exp() -> PcmExp {
    EXP.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
}

/// EXPERIMENT: the `pcmInfo` tv_pcm declares.
pub(crate) fn tv_pcm_info() -> String {
    let e = exp();
    if let Some(info) = e.tv_info {
        return info;
    }
    let bits = match e.tv_bits { 24 | 32 => e.tv_bits, _ => 16 };
    let channels = if e.tv_stereo { 2 } else { TV_PCM_CHANNELS.load(std::sync::atomic::Ordering::Acquire).max(2) };
    let hz = if e.tv_rate != 0 { e.tv_rate } else if e.rate != 0 { e.rate } else { 48_000 };
    let k = f64::from(hz) / 1000.0;
    let khz = if k.fract() == 0.0 { format!("{}", k as u32) } else { format!("{k}") };
    // libpf's `setPCMinfo` (webOS 26): `channelMode` is `mono`/`stereo`, or `"<N>-channel"` read
    // with sscanf (6 or more turns on pcm-multi-ch); `format` gives the sample width (it is passed to
    // the caps verbatim); `bitsPerSample` takes 8 or 16 only and is not used for the caps;
    // `sampleRate` takes 48, 44.1, 32, 24, 22.05, 16, 12 or 8 kHz, anything else falls to 44100.
    let mode = match channels { 1 => "mono".to_string(), 2 => "stereo".to_string(), n => format!("{n}-channel") };
    format!(r#"{{"format":"S{bits}LE","channelMode":"{mode}","layout":"interleaved","sampleRate":{khz},"bitsPerSample":16}}"#)
}

/// EXPERIMENT (`pcm_pad=1`): a layout LG's sink does not take (1, 3, 4, 5 or 7 channels) placed
/// by position into stereo, 5.1 or 7.1, the missing channels silent; a back centre goes to both
/// backs at -3 dB.
pub(super) fn plan_pad(order: c_int, channels: i32, mask: u64) -> Option<Mix> {
    let mask = match order {
        ORDER_NATIVE if mask.count_ones() as i32 == channels => mask,
        // A track that names no layout (Matroska PCM): FFmpeg's default for the count
        // (`av_channel_layout_default`: 2.1, 4.0, 5.0, 6.1), as an inference.
        ORDER_UNSPEC => {
            let m = default_mask(channels).or(match channels {
                3 => Some(FL | FR | LFE),
                4 => Some(FL | FR | FC | BC),
                5 => Some(FL | FR | FC | BL | BR),
                7 => Some(FL | FR | FC | LFE | BC | SL | SR),
                _ => None,
            })?;
            crate::player::log(&format!("ff: audio convert: EXPERIMENT {channels} ch with no layout: inferred from the count as {m:#x}"));
            m
        }
        _ => return None,
    };
    if channels == 1 {
        return Some(Mix { out_channels: 2, out_mask: FL | FR, out_name: "stereo", routes: vec![vec![(0, 1.0), (1, 1.0)]] });
    }
    let wide = mask & (SL | SR) != 0 && mask & (BL | BR | BC) != 0;
    let (out_channels, out_mask, out_name) = if wide { (8, 0xc3f, "7.1") } else { (6, 0x3f, "5.1") };
    const H: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let routes = (0..64)
        .map(|bit| 1u64 << bit)
        .filter(|b| mask & b != 0)
        .map(|b| match b {
            FL | FLC => vec![(0, 1.0)],
            FR | FRC => vec![(1, 1.0)],
            FC => vec![(2, 1.0)],
            LFE => vec![(3, 1.0)],
            BL => vec![(4, 1.0)],
            BR => vec![(5, 1.0)],
            SL if wide => vec![(6, 1.0)],
            SR if wide => vec![(7, 1.0)],
            SL => vec![(4, 1.0)],
            SR => vec![(5, 1.0)],
            BC => vec![(4, H), (5, H)],
            _ => vec![],
        })
        .collect();
    Some(Mix { out_channels, out_mask, out_name, routes })
}

/// One chunk as interleaved little-endian PCM of `bits` (16, 24 packed, or 32).
pub(super) fn interleave_bits(planes: &[Vec<f32>], bits: u32, seed: &mut u32, out: &mut Vec<u8>) {
    match bits {
        32 => interleave_s32(planes, out),
        24 => {
            let n = planes.first().map_or(0, Vec::len);
            out.clear();
            for i in 0..n {
                for plane in planes {
                    let v = (f64::from(plane[i]) * 8_388_608.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32;
                    out.extend_from_slice(&v.to_le_bytes()[..3]);
                }
            }
        }
        _ => interleave_s16(planes, true, seed, out),
    }
}

/// EXPERIMENT (`pcm_rate=`): libswresample at the parameters measured before (filter 64 taps,
/// phase shift 14, cutoff 0.95), planar float in and out.
pub(super) struct Resampler {
    swr: *mut SwrContext,
    channels: usize,
    pub out_rate: i32,
}
impl Resampler {
    pub(super) unsafe fn new(channels: usize, mask: u64, in_rate: i32, out_rate: i32) -> Result<Self, String> {
        if !super::swresample_ready() {
            return Err("no resampler in this build".into());
        }
        let layout = AVChannelLayout { order: ORDER_NATIVE, nb_channels: channels as c_int, u_mask: mask, opaque: std::ptr::null_mut() };
        let mut swr: *mut SwrContext = std::ptr::null_mut();
        if swr_alloc_set_opts2(&mut swr, &layout, fmt::FLTP, out_rate, &layout, fmt::FLTP, in_rate, 0, std::ptr::null_mut()) < 0 || swr.is_null() {
            return Err("the resampler would not allocate".into());
        }
        av_opt_set_int(swr as *mut c_void, b"filter_size\0".as_ptr() as *const c_char, 64, 0);
        av_opt_set_int(swr as *mut c_void, b"phase_shift\0".as_ptr() as *const c_char, 14, 0);
        av_opt_set_double(swr as *mut c_void, b"cutoff\0".as_ptr() as *const c_char, 0.95, 0);
        if swr_init(swr) < 0 {
            swr_free(&mut swr);
            return Err("the resampler would not open".into());
        }
        Ok(Self { swr, channels, out_rate })
    }
    pub(super) unsafe fn run(&mut self, planes: &[Vec<f32>]) -> Vec<Vec<f32>> {
        let n = planes.first().map_or(0, Vec::len) as c_int;
        let cap = swr_get_out_samples(self.swr, n).max(0) as usize + 16;
        let mut out: Vec<Vec<f32>> = (0..self.channels).map(|_| vec![0.0; cap]).collect();
        let outp: Vec<*mut u8> = out.iter_mut().map(|v| v.as_mut_ptr() as *mut u8).collect();
        let inp: Vec<*const u8> = planes.iter().map(|v| v.as_ptr() as *const u8).collect();
        let got = swr_convert(self.swr, outp.as_ptr(), cap as c_int, inp.as_ptr(), n).max(0) as usize;
        for v in &mut out {
            v.truncate(got);
        }
        out
    }
}
impl Drop for Resampler {
    fn drop(&mut self) {
        unsafe { swr_free(&mut self.swr) };
    }
}
/// EXPERIMENT (soft decoding): the demuxer converts the track although its codec is not one it
/// converts by default (DTS through FFmpeg's dca). Set by the engine for one playback.
pub(crate) static FORCE_CONVERT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// EXPERIMENT (`stereo_lpcm_rate=<Hz>` in the passthrough trigger): the one source rate Stereo
/// LPCM takes and declares as it is, instead of 48 kHz. 0 is 48 kHz.
pub(crate) static STEREO_RATE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// One PCM chunk for the bypass: 32 ms, as the carrier's.
const PCM_CHUNK_MS: i32 = 32;

/// The identity route for PCM to the bypass: every source channel to itself, in source order, for
/// the layouts LG's audiosink takes (stereo, 5.1 and 7.1, as Kodi's xbmc/xbmc#30556 sends them).
pub(super) fn plan_pcm(order: c_int, channels: i32, mask: u64) -> Option<Mix> {
    let mask = match order {
        ORDER_NATIVE if mask.count_ones() as i32 == channels => mask,
        ORDER_UNSPEC => default_mask(channels)?,
        _ => return None,
    };
    let out_name = match channels {
        2 => "stereo",
        6 => "5.1",
        8 => "7.1",
        _ => return None,
    };
    let routes = (0..channels as usize).map(|c| vec![(c, 1.0)]).collect();
    Some(Mix { out_channels: channels as usize, out_mask: mask, out_name, routes })
}

/// The stereo route for LG's PCM input: a stereo track as it is, a mono one on both sides.
/// Anything wider is not this route's (a downmix is a decoding route of its own).
pub(super) fn plan_stereo(order: c_int, channels: i32, mask: u64) -> Option<Mix> {
    let mask = match order {
        ORDER_NATIVE if mask.count_ones() as i32 == channels => mask,
        ORDER_UNSPEC => default_mask(channels)?,
        _ => return None,
    };
    // One entry per SOURCE channel, each naming the outputs it feeds (as `mix_into` reads them).
    let routes = match channels {
        1 => vec![vec![(0, 1.0), (1, 1.0)]],
        2 if mask == FL | FR => vec![vec![(0, 1.0)], vec![(1, 1.0)]],
        // EXPERIMENT (soft decoding): a wider track folded to stereo, ITU style (centre and each
        // surround at -3 dB into its side, LFE dropped), scaled so a full-scale sum cannot clip.
        3..=8 => {
            const H: f32 = std::f32::consts::FRAC_1_SQRT_2;
            let k = 1.0 / (1.0 + 2.0 * H);
            (0..64)
                .map(|bit| 1u64 << bit)
                .filter(|b| mask & b != 0)
                .map(|b| match b {
                    FL | FLC => vec![(0, k)],
                    FR | FRC => vec![(1, k)],
                    FC => vec![(0, k * H), (1, k * H)],
                    BL | SL => vec![(0, k * H)],
                    BR | SR => vec![(1, k * H)],
                    BC => vec![(0, k * H * H), (1, k * H * H)],
                    _ => vec![],
                })
                .collect()
        }
        _ => return None,
    };
    Some(Mix { out_channels: 2, out_mask: FL | FR, out_name: "stereo", routes })
}

/// One chunk as interleaved signed 16-bit little-endian, LG's PCM input. `dither` adds TPDF
/// noise of one 16-bit step before rounding (a source wider than 16 bit); without it a 16-bit
/// source is carried exactly. `seed` is the generator's state.
pub(super) fn interleave_s16(planes: &[Vec<f32>], dither: bool, seed: &mut u32, out: &mut Vec<u8>) {
    let n = planes.first().map_or(0, Vec::len);
    out.clear();
    out.reserve(n * planes.len() * 2);
    for i in 0..n {
        for plane in planes {
            let noise = if dither { uniform(seed) - uniform(seed) } else { 0.0 };
            let v = (f64::from(plane[i]) * 32_768.0 + noise).round().clamp(-32_768.0, 32_767.0) as i16;
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
}

/// A uniform value in [0, 1) from a linear congruential generator: dither, not cryptography.
fn uniform(seed: &mut u32) -> f64 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    f64::from(*seed >> 8) / f64::from(1u32 << 24)
}

/// One chunk of samples as interleaved signed 32-bit little-endian (`S32LE`), the sink's PCM
/// format: a 16- or 24-bit source is carried exactly.
pub(super) fn interleave_s32(planes: &[Vec<f32>], out: &mut Vec<u8>) {
    let n = planes.first().map_or(0, Vec::len);
    out.clear();
    out.reserve(n * planes.len() * 4);
    for i in 0..n {
        for plane in planes {
            let v = (f64::from(plane[i]) * 2_147_483_648.0).round().clamp(-2_147_483_648.0, 2_147_483_647.0) as i32;
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
}

/// How far a packet's timestamp may stray from the sample count before the count is re-anchored.
pub(super) const REANCHOR_NS: i64 = 100_000_000;

// FFmpeg's `AV_CH_*` channel bits (libavutil/channel_layout.h), stable across majors.
const FL: u64 = 1 << 0;
const FR: u64 = 1 << 1;
const FC: u64 = 1 << 2;
const LFE: u64 = 1 << 3;
const BL: u64 = 1 << 4;
const BR: u64 = 1 << 5;
const FLC: u64 = 1 << 6;
const FRC: u64 = 1 << 7;
const BC: u64 = 1 << 8;
const SL: u64 = 1 << 9;
const SR: u64 = 1 << 10;
/// `AV_CH_LAYOUT_5POINT1` (side surrounds): the AC-3 output's 5.1, in native order FL FR FC LFE SL SR.
const OUT_5_1: u64 = FL | FR | FC | LFE | SL | SR;

/// `AVChannelOrder`: `AV_CHANNEL_ORDER_UNSPEC` and `AV_CHANNEL_ORDER_NATIVE`.
const ORDER_UNSPEC: c_int = 0;
const ORDER_NATIVE: c_int = 1;

/// `AVSampleFormat`, a plain sequential enum unchanged since FFmpeg 1.x.
mod fmt {
    pub const U8: i32 = 0;
    pub const S16: i32 = 1;
    pub const S32: i32 = 2;
    pub const FLT: i32 = 3;
    pub const DBL: i32 = 4;
    pub const U8P: i32 = 5;
    pub const S16P: i32 = 6;
    pub const S32P: i32 = 7;
    pub const FLTP: i32 = 8;
    pub const DBLP: i32 = 9;
    pub const S64: i32 = 10;
    pub const S64P: i32 = 11;
}

/// How each source channel reaches the AC-3 output.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Mix {
    /// Output channels: 1, 2 or 6.
    pub out_channels: usize,
    /// The output layout's mask, in the same bits.
    pub out_mask: u64,
    /// FFmpeg's name for the output layout, for the encoder's `ch_layout` option.
    pub out_name: &'static str,
    /// Per source channel, in source order: (output channel, gain).
    pub routes: Vec<Vec<(usize, f32)>>,
}

/// The default layout FFmpeg gives a channel count it was told nothing else about.
fn default_mask(channels: i32) -> Option<u64> {
    match channels {
        1 => Some(FC),
        2 => Some(FL | FR),
        6 => Some(OUT_5_1),
        8 => Some(OUT_5_1 | BL | BR),
        _ => None,
    }
}

/// The mix for a source layout: `order`/`channels`/`mask` as `AVChannelLayout` carries them.
/// `None` for a layout the AC-3 output cannot represent without losing a channel (heights, wides,
/// custom maps), and for more than 7.1.
pub(super) fn plan_mix(order: c_int, channels: i32, mask: u64) -> Option<Mix> {
    let mask = match order {
        ORDER_NATIVE if mask.count_ones() as i32 == channels => mask,
        ORDER_UNSPEC => default_mask(channels)?,
        _ => return None,
    };
    if channels < 1 || channels > nj_platform::devcaps::CONVERTED_AUDIO_MAX_CHANNELS as i32 {
        return None;
    }
    if mask & !(FL | FR | FC | LFE | BL | BR | FLC | FRC | BC | SL | SR) != 0 {
        return None;
    }
    if mask == FC {
        return Some(Mix { out_channels: 1, out_mask: FC, out_name: "mono", routes: vec![vec![(0, 1.0)]] });
    }
    if mask == FL | FR {
        return Some(Mix {
            out_channels: 2,
            out_mask: FL | FR,
            out_name: "stereo",
            routes: vec![vec![(0, 1.0)], vec![(1, 1.0)]],
        });
    }
    // Everything else becomes 5.1: fronts to fronts, every surround pair to the side pair.
    let target = |bit: u64| -> &'static [usize] {
        match bit {
            FL | FLC => &[0],
            FR | FRC => &[1],
            FC => &[2],
            LFE => &[3],
            SL | BL => &[4],
            SR | BR => &[5],
            BC => &[4, 5],
            _ => &[],
        }
    };
    let bits: Vec<u64> = (0..64).map(|i| 1u64 << i).filter(|b| mask & b != 0).collect();
    let mut sources = [0u32; 6];
    for b in &bits {
        for &o in target(*b) {
            sources[o] += 1;
        }
    }
    let routes = bits
        .iter()
        .map(|b| {
            let outs = target(*b);
            outs.iter()
                .map(|&o| {
                    // A channel shared out (the back centre) or joining another goes in at -3 dB, so
                    // two full-scale sources summed stay near full scale; the clamp catches the rest.
                    let gain = if outs.len() > 1 || sources[o] > 1 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
                    (o, gain)
                })
                .collect()
        })
        .collect();
    Some(Mix { out_channels: 6, out_mask: OUT_5_1, out_name: "5.1", routes })
}

/// Bytes per sample of a sample format, planar or not; `None` for one this module does not read.
pub(super) fn bytes_per_sample(format: i32) -> Option<usize> {
    match format {
        fmt::U8 | fmt::U8P => Some(1),
        fmt::S16 | fmt::S16P => Some(2),
        fmt::S32 | fmt::S32P | fmt::FLT | fmt::FLTP => Some(4),
        fmt::DBL | fmt::DBLP | fmt::S64 | fmt::S64P => Some(8),
        _ => None,
    }
}

fn is_planar(format: i32) -> bool {
    (fmt::U8P..=fmt::DBLP).contains(&format) || format == fmt::S64P
}

/// One sample as a float in [-1, 1].
fn sample(format: i32, b: &[u8]) -> f32 {
    match format {
        fmt::U8 | fmt::U8P => (f32::from(b[0]) - 128.0) / 128.0,
        fmt::S16 | fmt::S16P => f32::from(i16::from_ne_bytes([b[0], b[1]])) / 32_768.0,
        fmt::S32 | fmt::S32P => i32::from_ne_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0,
        fmt::FLT | fmt::FLTP => f32::from_ne_bytes([b[0], b[1], b[2], b[3]]),
        fmt::DBL | fmt::DBLP => f64::from_ne_bytes(b[..8].try_into().unwrap()) as f32,
        fmt::S64 | fmt::S64P => (i64::from_ne_bytes(b[..8].try_into().unwrap()) as f64 / 9_223_372_036_854_775_808.0) as f32,
        _ => 0.0,
    }
}

/// Convert `samples` frames of decoded audio (`planes` as the decoder left them: one plane per
/// channel when planar, else one interleaved plane) through `mix`, appending to `out`, one `Vec`
/// per output channel. False when the planes are shorter than the frame says.
pub(super) fn mix_into(format: i32, planes: &[&[u8]], channels: usize, samples: usize, mix: &Mix, out: &mut [Vec<f32>]) -> bool {
    let Some(bps) = bytes_per_sample(format) else { return false };
    let planar = is_planar(format);
    let need = if planar { samples * bps } else { samples * channels * bps };
    let wanted_planes = if planar { channels } else { 1 };
    if planes.len() < wanted_planes || planes[..wanted_planes].iter().any(|p| p.len() < need) || mix.routes.len() != channels {
        return false;
    }
    let base: Vec<usize> = out.iter().map(Vec::len).collect();
    for o in out.iter_mut() {
        o.resize(o.len() + samples, 0.0);
    }
    for (ch, routes) in mix.routes.iter().enumerate() {
        for i in 0..samples {
            let at = if planar { &planes[ch][i * bps..] } else { &planes[0][(i * channels + ch) * bps..] };
            let v = sample(format, at);
            for &(o, gain) in routes {
                out[o][base[o] + i] += v * gain;
            }
        }
    }
    for (o, start) in out.iter_mut().zip(base) {
        for v in &mut o[start..] {
            *v = v.clamp(-1.0, 1.0);
        }
    }
    true
}

/// Mixed samples waiting for a whole AC-3 frame, and the clock that stamps each frame.
#[derive(Debug)]
pub(super) struct Fifo {
    pub chans: Vec<Vec<f32>>,
    rate: i64,
    /// Content time of the first sample counted by `emitted`.
    base_ns: Option<i64>,
    /// Samples handed out since `base_ns`.
    emitted: i64,
}

impl Fifo {
    pub(super) fn new(channels: usize, rate: i32) -> Self {
        Self { chans: vec![Vec::new(); channels], rate: i64::from(rate), base_ns: None, emitted: 0 }
    }

    fn pending(&self) -> i64 {
        self.chans[0].len() as i64
    }

    fn at(&self, samples: i64) -> i64 {
        let base = self.base_ns.unwrap_or(0);
        base + (i128::from(samples) * 1_000_000_000 / i128::from(self.rate)) as i64
    }

    /// Before appending decoded audio whose packet said `pts_ns`. False while there is no anchor
    /// to count from yet (no timestamp seen since the reset): the caller drops that audio.
    pub(super) fn anchor(&mut self, pts_ns: Option<i64>) -> bool {
        match (self.base_ns, pts_ns) {
            (None, None) => false,
            (None, Some(pts)) => {
                self.base_ns = Some(pts);
                self.emitted = 0;
                true
            }
            (Some(_), None) => true,
            (Some(_), Some(pts)) => {
                let expected = self.at(self.emitted + self.pending());
                if (pts - expected).abs() > REANCHOR_NS {
                    for c in &mut self.chans {
                        c.clear();
                    }
                    self.base_ns = Some(pts);
                    self.emitted = 0;
                }
                true
            }
        }
    }

    /// Take one frame of `n` samples per channel, if there is one: its content time and samples.
    pub(super) fn pop(&mut self, n: usize) -> Option<(i64, Vec<Vec<f32>>)> {
        if n == 0 || self.chans[0].len() < n {
            return None;
        }
        let pts = self.at(self.emitted);
        self.emitted += n as i64;
        Some((pts, self.chans.iter_mut().map(|c| c.drain(..n).collect()).collect()))
    }

    /// Forget everything: a seek or a reopen.
    pub(super) fn reset(&mut self) {
        for c in &mut self.chans {
            c.clear();
        }
        self.base_ns = None;
        self.emitted = 0;
    }
}

/// The AC-3 bit rate for an output width.
pub(super) fn ac3_bitrate(channels: usize) -> i64 {
    match channels {
        1 => 192_000,
        2 => 256_000,
        _ => 640_000,
    }
}

/// The E-AC-3 bit rate for an output width at `rate`. 5.1 follows the *E-AC-3 bitrate* row:
/// 2048 kb/s in three-block frames of 768 samples (`standard` false), or 1024 kb/s in the
/// standard six-block frames every decoder takes; each within the encoder's ceiling for its frame
/// at that rate (2048 words: 1881.6 or 940.8 kb/s at 44.1 kHz), in its own integer order, or a
/// rate a hair over it falls back to shorter frames. Stereo 384 kb/s, mono 192, both six-block.
/// Measured: an LG G6 decoding it under WOW Orchestra and an LG soundbar decoding it on eARC both
/// played 2048 kb/s; one-block frames (6144 kb/s) lost two surround tones by 6-7 dB on the G6 and
/// played silence on the soundbar.
pub(super) fn eac3_bitrate(channels: usize, rate: i32, standard: bool) -> i64 {
    let (wanted, frame_samples) = match channels {
        1 => (192_000, 1536),
        2 => (384_000, 1536),
        _ if standard => (1_024_000, 1536),
        _ => (2_048_000, 768),
    };
    wanted.min(2048 * i64::from(rate) / frame_samples * 16)
}

/// Should the demuxer convert the selected track? `declared` is the codec the route carries, which
/// the Load declared as AC-3 (`player::engine::load_audio_codec`).
pub(super) fn wants_conversion(declared: &str) -> bool {
    if FORCE_CONVERT.load(std::sync::atomic::Ordering::Acquire) {
        return true;
    }
    let id = nj_platform::devcaps::audio_codec_id(declared);
    nj_platform::devcaps::CONVERTED_AUDIO_CODECS.split(',').any(|c| c == id)
}

#[inline]
unsafe fn peek_i32(base: *const c_void, off: usize) -> i32 {
    *((base as *const u8).add(off) as *const i32)
}

#[inline]
unsafe fn frame_plane(frame: *const c_void, i: usize) -> *mut u8 {
    *((frame as *const u8).add(OFF_FRAME_DATA + i * std::mem::size_of::<*mut u8>()) as *const *mut u8)
}

/// The decoder, the AC-3 encoder and the mix between them, for one opened track.
pub(super) struct Converter {
    dec: *mut AVCodecContext,
    enc: *mut AVCodecContext,
    dec_frame: *mut c_void,
    enc_frame: *mut c_void,
    pkt: *mut AVPacket,
    mix: Mix,
    fifo: Fifo,
    frame_size: usize,
    rate: i32,
    in_channels: i32,
    /// Packets the decoder rejected, for one log line per run of them.
    bad_packets: u32,
    /// "TRUEHD 8ch -> AC3 5.1 640k", for the log.
    pub desc: String,
    /// Decode to PCM for the audio bypass ([`PCM_OUT`]): no AC-3 encoder.
    pcm: bool,
    /// Stereo S16 at 48 kHz for LG's PCM input ([`STEREO_OUT`]), whether to dither, and the
    /// dither's generator state.
    stereo: bool,
    /// EXPERIMENT: tv_pcm output and its width, and the `pcm_rate=` resampler.
    tv: bool,
    tv_bits: u32,
    resampler: Option<Resampler>,
    dither: bool,
    seed: u32,
    /// EXPERIMENT: the first decoded frame's format has been logged.
    logged_format: bool,
}

// The contexts are only ever touched by the demux thread that owns the Converter.
unsafe impl Send for Converter {}

impl Converter {
    /// Open a converter for the stream `cp` describes, or say why not.
    pub(super) unsafe fn open(cp: *const AVCodecParameters) -> Result<Converter, String> {
        let name = std::ffi::CStr::from_ptr(avcodec_get_name((*cp).codec_id)).to_string_lossy().into_owned();
        let rate = (*cp).sample_rate;
        let ex = exp();
        let tv = TV_PCM_OUT.load(std::sync::atomic::Ordering::Acquire);
        let pcm = !tv && PCM_OUT.load(std::sync::atomic::Ordering::Acquire);
        let stereo = !tv && !pcm && STEREO_OUT.load(std::sync::atomic::Ordering::Acquire);
        let eac3 = EAC3_OUT.load(std::sync::atomic::Ordering::Acquire);
        let (enc_name, label): (&[u8], &str) = if eac3 { (b"eac3\0", "E-AC-3") } else { (b"ac3\0", "AC-3") };
        let declared = match STEREO_RATE.load(std::sync::atomic::Ordering::Relaxed) {
            0 => 48_000,
            hz => hz as i32,
        };
        if stereo && rate != declared {
            return Err(format!("{name} at {rate} Hz: the TV's stereo PCM input is declared at {declared} Hz"));
        }
        if !tv && !pcm && !stereo && !AC3_RATES.contains(&rate) {
            return Err(format!("{name} at {rate} Hz: AC-3 carries 48, 44.1 and 32 kHz only"));
        }
        let layout = &(*cp).ch_layout;
        let planned = if tv && ex.tv_stereo {
            plan_stereo(layout.order, layout.nb_channels, layout.u_mask)
        } else if pcm || tv {
            plan_pcm(layout.order, layout.nb_channels, layout.u_mask)
                .or_else(|| if ex.pad { plan_pad(layout.order, layout.nb_channels, layout.u_mask) } else { None })
        } else if stereo {
            plan_stereo(layout.order, layout.nb_channels, layout.u_mask)
        } else {
            plan_mix(layout.order, layout.nb_channels, layout.u_mask)
        };
        let Some(mix) = planned else {
            return Err(format!(
                "{name} layout order={} channels={} mask={:#x} has no {} route",
                layout.order, layout.nb_channels, layout.u_mask,
                if pcm { "PCM bypass" } else if stereo { "stereo PCM" } else { "AC-3" }
            ));
        };
        crate::player::log(&format!(
            "ff: audio convert: EXPERIMENT source {name} profile {} {} ch {rate} Hz, {} bits",
            (*cp).profile,
            layout.nb_channels,
            (*cp).bits_per_raw_sample.max((*cp).bits_per_coded_sample)
        ));
        let codec = avcodec_find_decoder((*cp).codec_id);
        if codec.is_null() {
            return Err(format!("no {name} decoder in this build"));
        }
        let mut c = Converter {
            dec: avcodec_alloc_context3(codec),
            enc: std::ptr::null_mut(),
            dec_frame: av_frame_alloc(),
            enc_frame: av_frame_alloc(),
            pkt: av_packet_alloc(),
            fifo: Fifo::new(mix.out_channels, rate),
            frame_size: 0,
            rate,
            in_channels: layout.nb_channels,
            bad_packets: 0,
            desc: String::new(),
            pcm,
            stereo,
            tv: false,
            tv_bits: 16,
            resampler: None,
            dither: false,
            seed: 0x2545_f491,
            logged_format: false,
            mix,
        };
        if c.dec.is_null() || c.dec_frame.is_null() || c.enc_frame.is_null() || c.pkt.is_null() {
            return Err("allocation failed".into());
        }
        if avcodec_parameters_to_context(c.dec, cp) < 0 || avcodec_open2(c.dec, codec, std::ptr::null_mut()) < 0 {
            return Err(format!("{name} decoder would not open"));
        }
        if stereo {
            let bits = (*cp).bits_per_raw_sample.max((*cp).bits_per_coded_sample);
            c.dither = bits > 16;
            // 32 ms a chunk, as the carrier's.
            c.frame_size = 1536;
            c.desc = format!(
                "{} {}ch {rate} Hz -> PCM S16LE stereo {rate} Hz{} (the TV's PCM input)",
                name.to_uppercase(),
                c.in_channels,
                if c.dither { ", dithered" } else { "" }
            );
            return Ok(c);
        }
        if pcm || tv {
            c.frame_size = (rate * PCM_CHUNK_MS / 1000).max(1) as usize;
            let mut out_rate = rate;
            if ex.rate != 0 && ex.rate as i32 != rate {
                let r = Resampler::new(c.mix.out_channels, c.mix.out_mask, rate, ex.rate as i32)?;
                out_rate = r.out_rate;
                c.resampler = Some(r);
            }
            c.tv = tv;
            c.tv_bits = match ex.tv_bits { 24 | 32 => ex.tv_bits, _ => 16 };
            crate::player::log(&format!(
                "ff: audio convert: EXPERIMENT {} {} ch {rate} Hz -> {} ch {out_rate} Hz{}{}; channel routes {:?}",
                if tv { "tv_pcm" } else { "LPCM via GStreamer" },
                c.in_channels,
                c.mix.out_channels,
                if c.resampler.is_some() { " (libswresample: filter 64, phase shift 14, cutoff 0.95)" } else { "" },
                if tv { format!(", S{}LE", c.tv_bits) } else { String::new() },
                c.mix.routes
            ));
            if tv {
                c.desc = format!("{} {}ch -> PCM S{}LE {}ch {out_rate} Hz (tv_pcm, Starfish)", name.to_uppercase(), c.in_channels, c.tv_bits, c.mix.out_channels);
                return Ok(c);
            }
            let rate = out_rate;
            PCM_RATE.store(rate as u32, std::sync::atomic::Ordering::Release);
            PCM_CHANNELS.store(c.mix.out_channels as u32, std::sync::atomic::Ordering::Release);
            c.desc = format!("{} {}ch -> PCM S32LE {}ch {rate} Hz (audio bypass)", name.to_uppercase(), c.in_channels, c.mix.out_channels);
            return Ok(c);
        }
        let ac3 = avcodec_find_encoder_by_name(enc_name.as_ptr() as *const c_char);
        if ac3.is_null() {
            return Err(format!("no {label} encoder in this build"));
        }
        c.enc = avcodec_alloc_context3(ac3);
        if c.enc.is_null() {
            return Err("allocation failed".into());
        }
        let standard = nj_platform::devcaps::eac3_rate() == nj_platform::devcaps::Eac3Rate::Standard;
        let bitrate = if eac3 { eac3_bitrate(c.mix.out_channels, rate, standard) } else { ac3_bitrate(c.mix.out_channels) };
        // Format, rate and layout go in through a library-allocated AVCodecParameters (its fields
        // are modelled and asserted; AVCodecContext's are not, and FFmpeg 9 has no `sample_fmt`
        // option): read the fresh context out, set the three, copy it back. The bit rate is an
        // ordinary option, set after, since the copy carries the parameters' own (zero) rate.
        let par = avcodec_parameters_alloc();
        if par.is_null() {
            return Err("allocation failed".into());
        }
        let copied = avcodec_parameters_from_context(par, c.enc) >= 0 && {
            (*par).format = fmt::FLTP;
            (*par).sample_rate = rate;
            (*par).ch_layout = AVChannelLayout {
                order: ORDER_NATIVE,
                nb_channels: c.mix.out_channels as c_int,
                u_mask: c.mix.out_mask,
                opaque: std::ptr::null_mut(),
            };
            avcodec_parameters_to_context(c.enc, par) >= 0
        };
        avcodec_parameters_free(&mut { par });
        if !copied {
            return Err(format!("{label} encoder parameters would not copy"));
        }
        let b = std::ffi::CString::new(bitrate.to_string()).unwrap();
        let r = av_opt_set(c.enc as *mut c_void, b"b\0".as_ptr() as *const c_char, b.as_ptr(), 0);
        if r < 0 {
            return Err(format!("{label} encoder refused b={bitrate} ({r})"));
        }
        let r = avcodec_open2(c.enc, ac3, std::ptr::null_mut());
        if r < 0 {
            return Err(format!("{label} encoder would not open ({r})"));
        }
        // Read the encoder's settings back through the library's own copy (sizes are its
        // problem): the rate, width, format and frame size it actually opened with.
        let par = avcodec_parameters_alloc();
        if par.is_null() {
            return Err("allocation failed".into());
        }
        let ok = avcodec_parameters_from_context(par, c.enc) >= 0
            && (*par).sample_rate == rate
            && (*par).ch_layout.nb_channels as usize == c.mix.out_channels
            && (*par).format == fmt::FLTP
            && (*par).frame_size > 0;
        let frame_size = (*par).frame_size;
        avcodec_parameters_free(&mut { par });
        if !ok {
            return Err(format!("{label} encoder self-check failed"));
        }
        c.frame_size = frame_size as usize;
        let f = c.enc_frame;
        poke_i32(f, OFF_FRAME_NB_SAMPLES, frame_size);
        poke_i32(f, OFF_FRAME_FORMAT, fmt::FLTP);
        poke_i32(f, OFF_FRAME_SAMPLE_RATE, rate);
        *((f as *mut u8).add(OFF_FRAME_CH_LAYOUT) as *mut AVChannelLayout) = AVChannelLayout {
            order: ORDER_NATIVE,
            nb_channels: c.mix.out_channels as c_int,
            u_mask: c.mix.out_mask,
            opaque: std::ptr::null_mut(),
        };
        if av_frame_get_buffer(f, 0) < 0 {
            return Err("AC-3 frame buffer allocation failed".into());
        }
        c.desc = format!(
            "{} {}ch -> {} {} {}k",
            name.to_uppercase(),
            c.in_channels,
            if eac3 { "EAC3" } else { "AC3" },
            c.mix.out_name,
            bitrate / 1000
        );
        Ok(c)
    }

    /// Decode one demuxed packet and append the finished AC-3 frames to `out` as (content time ns,
    /// bytes). `pts_ns` is the packet's own timestamp. An undecodable packet is skipped; `Err` is
    /// a stream that changed shape mid-play, which the caller treats as unfeedable.
    pub(super) unsafe fn push(&mut self, pkt: *mut AVPacket, pts_ns: Option<i64>, out: &mut Vec<(i64, Vec<u8>)>) -> Result<(), String> {
        if avcodec_send_packet(self.dec, pkt) < 0 {
            self.bad_packets += 1;
            if self.bad_packets == 1 {
                crate::player::log("ff: audio convert: the decoder rejected a packet; skipping");
            }
            return Ok(());
        }
        self.bad_packets = 0;
        let f = self.dec_frame;
        let mut first = true;
        while avcodec_receive_frame(self.dec, f) == 0 {
            let samples = peek_i32(f, OFF_FRAME_NB_SAMPLES).max(0) as usize;
            let format = peek_i32(f, OFF_FRAME_FORMAT);
            let rate = peek_i32(f, OFF_FRAME_SAMPLE_RATE);
            let channels = peek_i32(f, OFF_FRAME_CH_LAYOUT + 4);
            if !self.logged_format {
                self.logged_format = true;
                // FFmpeg's dca gives S32P (or S16P) when it decodes DTS-HD MA's lossless XLL layer,
                // FLTP when it decodes only the lossy core.
                let what = match format {
                    fmt::FLTP => "FLTP (a lossy decode: for DTS, the core only)",
                    fmt::S32P | fmt::S16P | fmt::S32 | fmt::S16 => "integer PCM (lossless: for DTS-HD MA, the XLL layer)",
                    _ => "another format",
                };
                crate::player::log(&format!(
                    "ff: audio convert: EXPERIMENT first decoded frame: {channels} ch, {rate} Hz, sample format {format} = {what}; out {} ch",
                    self.mix.out_channels
                ));
            }
            if rate != self.rate || channels != self.in_channels {
                av_frame_unref(f);
                return Err(format!("source changed to {rate} Hz / {channels}ch mid-stream"));
            }
            // Only the packet's first frame carries its timestamp; the rest continue the count.
            let anchored = self.fifo.anchor(if first { pts_ns } else { None });
            first = false;
            if anchored {
                let Some(bps) = bytes_per_sample(format) else {
                    av_frame_unref(f);
                    return Err(format!("decoder sample format {format} is not one this converter reads"));
                };
                let ch = channels as usize;
                let (n_planes, len) = if is_planar(format) { (ch, samples * bps) } else { (1, samples * ch * bps) };
                let planes: Vec<&[u8]> = (0..n_planes)
                    .map(|i| {
                        let p = frame_plane(f, i);
                        if p.is_null() { &[][..] } else { std::slice::from_raw_parts(p, len) }
                    })
                    .collect();
                if !mix_into(format, &planes, ch, samples, &self.mix, &mut self.fifo.chans) {
                    av_frame_unref(f);
                    return Err("decoded frame is shorter than it says".into());
                }
            }
            av_frame_unref(f);
            self.encode(out)?;
        }
        Ok(())
    }

    unsafe fn encode(&mut self, out: &mut Vec<(i64, Vec<u8>)>) -> Result<(), String> {
        if self.stereo {
            while let Some((pts, planes)) = self.fifo.pop(self.frame_size) {
                let mut bytes = Vec::new();
                interleave_s16(&planes, self.dither, &mut self.seed, &mut bytes);
                out.push((pts, bytes));
            }
            return Ok(());
        }
        if self.pcm || self.tv {
            while let Some((pts, planes)) = self.fifo.pop(self.frame_size) {
                let planes = match self.resampler.as_mut() {
                    Some(r) => r.run(&planes),
                    None => planes,
                };
                if planes.first().map_or(true, Vec::is_empty) {
                    continue;
                }
                let mut bytes = Vec::new();
                if self.tv {
                    interleave_bits(&planes, self.tv_bits, &mut self.seed, &mut bytes);
                } else {
                    interleave_s32(&planes, &mut bytes);
                }
                out.push((pts, bytes));
            }
            return Ok(());
        }
        while let Some((pts, planes)) = self.fifo.pop(self.frame_size) {
            let f = self.enc_frame;
            if av_frame_make_writable(f) < 0 {
                return Err("AC-3 frame not writable".into());
            }
            for (c, plane) in planes.iter().enumerate() {
                std::ptr::copy_nonoverlapping(plane.as_ptr(), frame_plane(f, c) as *mut f32, self.frame_size);
            }
            poke_i64(f, OFF_FRAME_PTS, (i128::from(pts) * i128::from(self.rate) / 1_000_000_000) as i64);
            if avcodec_send_frame(self.enc, f) < 0 {
                return Err("AC-3 encoder refused a frame".into());
            }
            while avcodec_receive_packet(self.enc, self.pkt) == 0 {
                let p = self.pkt;
                if !(*p).data.is_null() && (*p).size > 0 {
                    out.push((pts, std::slice::from_raw_parts((*p).data, (*p).size as usize).to_vec()));
                }
                av_packet_unref(p);
            }
        }
        Ok(())
    }

    /// A seek: forget the decoder's state and the samples in hand; the next packet re-anchors.
    pub(super) unsafe fn reset(&mut self) {
        avcodec_flush_buffers(self.dec);
        self.fifo.reset();
    }
}

impl Drop for Converter {
    fn drop(&mut self) {
        unsafe {
            av_packet_free(&mut self.pkt);
            av_frame_free(&mut self.enc_frame);
            av_frame_free(&mut self.dec_frame);
            if !self.enc.is_null() {
                avcodec_free_context(&mut self.enc);
            }
            if !self.dec.is_null() {
                avcodec_free_context(&mut self.dec);
            }
        }
    }
}

#[cfg(test)]
#[path = "ff_audio_convert_tests.rs"]
mod tests;

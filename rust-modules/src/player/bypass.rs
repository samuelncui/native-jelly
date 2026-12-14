//! Lossless audio to an eARC receiver without root, where LG's audiosink has a pass-through mode
//! (tested on an LG G6, webOS 26 release 11.2.0, with an LG soundbar on eARC).
//! Kodi's route (xbmc/xbmc#30556): the app plays the bitstream through LG's audiosink in its own
//! GStreamer pipeline, which the set's audio service then routes to eARC untouched
//! (`docs/playback-settings.md`, "Lossless audio to receiver").
//!
//! The title's Load declares no audio, so Starfish plays the picture alone. The demuxer packs the
//! track as for the DD+ carrier ([`super::es_carrier`]: TrueHD as MAT, DTS, a core alone or with
//! its HD extension, as type IV, always on the 8-channel 192 kHz carrier) and queues each 32 ms
//! chunk as the AU of the audio lane;
//! `engine::feed_audio_lane` hands each one to [`push`] instead of Starfish's Feed, with the
//! timestamp it would have been fed with. `src/audio_bypass.c` plays them on Starfish's clock and
//! base time, each at its running time in Starfish's video segment, so the pump's priming, feed
//! pacing, pause and seek drive the sound as they drive the picture.
//!
//! Main thread: [`arm`] before the Load (the demuxer then packs for the bypass), [`tick`] every pump
//! frame (attaches once the Load has returned and made its pipeline, then follows Starfish's
//! pipeline), [`flush`] on an in-place seek, [`stop`] at teardown. The stream is registered with the
//! audio service from GStreamer's streaming thread right before its first buffer reaches the sink
//! ([`nj_bypass_connect`], as LG's own player does it) and unregistered after [`stop`].
//!
//! **Chosen, it is followed as chosen.** A row of Settings → Audio output set to GStreamer
//! passthrough (LPCM: LPCM via GStreamer) arms the bypass for that format on any set and any sound
//! output: no firmware, capability or output check, and no automatic fallback. A set or receiver
//! that cannot take it plays silence, the event log says where it stopped (`bypass:` lines), and
//! the owner sets the row back to Automatic (`docs/playback-settings.md`).
//!
//! The eARC output is left as the audio service sets it: Kodi writes the ALSA control `Sndout EARC
//! Outputtype` back to mixed PCM around each pipeline, and this app writes no ALSA control. It stays
//! in pass-through after a bypass until the next playback sets it, which then plays normally.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use nj_base::task::MainThread;

use super::{log, sink};

/// What this set's GStreamer offers the bypass (`FACT_*` in `src/audio_bypass.c`), for the App
/// start-up check (`devcaps::readiness`). Any thread; worked out once. Asks the installed sink
/// itself, not [`sink`], whose release fence answers nothing: the facts do not touch the playback.
pub(crate) fn gst_facts() -> u32 {
    nj_platform::tv::sink::installed().audio_bypass_facts()
}

/// The stream being played, from [`arm`]. `pipeline_id` is its own id with the audio service, not
/// the Starfish Load's media id: registered under the media id, the stream was gone from the audio
/// service again during playback (`UMI/getStatus` listed no pipeline 12 s in, and the soundbar got
/// silence; an LG G6, webOS 26, 2026-12-14), as the media framework manages that id itself.
#[derive(Clone)]
struct Stream {
    truehd: bool,
    atmos: bool,
    /// Multichannel PCM ([`arm_pcm`]), not a bitstream on the carrier.
    pcm: bool,
    pipeline_id: String,
}

/// A pipeline id of the bypass's own for one playback: 31 hex digits, unique in this process.
fn own_pipeline_id() -> String {
    static SEQ: AtomicU32 = AtomicU32::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mixed = nanos ^ (u128::from(std::process::id()) << 96) ^ (u128::from(SEQ.fetch_add(1, Ordering::Relaxed)) << 80);
    format!("{:031x}", mixed & ((1u128 << 124) - 1))
}

static STREAM: Mutex<Option<Stream>> = Mutex::new(None);
/// The audio service client that registered the stream, held until the stream is removed: the
/// service drops a pipeline when the client that registered it leaves the bus.
static BUS: Mutex<Option<Box<dyn nj_platform::tv::AudioSession>>> = Mutex::new(None);
static ATTACHED: AtomicBool = AtomicBool::new(false);
/// libpf's pipeline count before this playback's Load: attach only to a pipeline made after it.
static PIPELINES_BEFORE: AtomicU32 = AtomicU32::new(0);
/// This playback sends PCM, not the carrier: the AUs are interleaved samples from the converter.
static PCM: AtomicBool = AtomicBool::new(false);
/// The PCM format was handed to the pipeline for this playback.
static FORMAT_SET: AtomicBool = AtomicBool::new(false);

/// The playback being started plays its sound through the bypass: pack for it, and remember libpf's
/// pipeline count so [`tick`] attaches to this Load's pipeline.
pub(crate) fn arm(truehd: bool, atmos: bool) {
    super::es_carrier::set_bypass(truehd);
    PCM.store(false, Ordering::Release);
    FORMAT_SET.store(false, Ordering::Release);
    PIPELINES_BEFORE.store(sink().audio_bypass_pipelines(), Ordering::Release);
    ATTACHED.store(false, Ordering::Release);
    *STREAM.lock().unwrap_or_else(|e| e.into_inner()) = Some(Stream { truehd, atmos, pcm: false, pipeline_id: own_pipeline_id() });
    log(&format!(
        "bypass: armed for {}{} (8 channels, 192 kHz, Load without audio)",
        if truehd { "TrueHD as MAT" } else { "DTS as type IV" },
        if atmos { ", Atmos" } else { "" }
    ));
}

/// The playback being started plays its LPCM track (`what`, for the log) through the bypass as
/// multichannel PCM: the converter reads it into interleaved 32-bit samples at the source's rate
/// and channels (`ff::audio_convert::PCM_OUT`) instead of encoding AC-3, and the pipeline takes
/// them as raw PCM, as Kodi's xbmc/xbmc#30556 does. Measured behind the `lpcm-bypass` debug
/// trigger first.
pub(crate) fn arm_pcm(what: &str) {
    crate::ff::audio_convert::PCM_OUT.store(true, Ordering::Release);
    crate::ff::audio_convert::PCM_RATE.store(0, Ordering::Release);
    crate::ff::audio_convert::PCM_CHANNELS.store(0, Ordering::Release);
    PCM.store(true, Ordering::Release);
    FORMAT_SET.store(false, Ordering::Release);
    PIPELINES_BEFORE.store(sink().audio_bypass_pipelines(), Ordering::Release);
    ATTACHED.store(false, Ordering::Release);
    *STREAM.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(Stream { truehd: false, atmos: false, pcm: true, pipeline_id: own_pipeline_id() });
    log(&format!("bypass: armed for {what} as multichannel PCM (the source's rate and channels, Load without audio)"));
}

/// Is the playback's sound going through the bypass?
pub(crate) fn on() -> bool {
    super::es_carrier::bypass() || PCM.load(Ordering::Acquire)
}

/// Every pump frame. `loaded`: the Load has returned (the engine is past `Stage::Loading`).
pub(crate) fn tick(mt: &MainThread, loaded: bool) {
    if !on() {
        return;
    }
    if !ATTACHED.load(Ordering::Acquire) {
        if !loaded || sink().audio_bypass_pipelines() == PIPELINES_BEFORE.load(Ordering::Acquire) {
            return;
        }
        // SAFETY: main thread, after this playback's Load returned and made the newest pipeline.
        if unsafe { sink().audio_bypass_attach(mt) } == 0 {
            return;
        }
        ATTACHED.store(true, Ordering::Release);
    }
    // SAFETY: main thread, attached.
    unsafe { sink().audio_bypass_tick(mt) };
}

/// One audio-lane AU (a packed chunk, [`super::es_carrier::take_chunk`]) at the Starfish feed
/// timestamp `pts`: the reply byte of a Feed, `b'O'` taken, `b'B'` not now.
pub(crate) fn push(mt: &MainThread, au: &[u8], pts: i64) -> u8 {
    thread_local! {
        static CHUNK: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    if !ATTACHED.load(Ordering::Acquire) {
        return b'B';
    }
    if PCM.load(Ordering::Acquire) {
        if !FORMAT_SET.load(Ordering::Acquire) {
            let rate = crate::ff::audio_convert::PCM_RATE.load(Ordering::Acquire);
            let channels = crate::ff::audio_convert::PCM_CHANNELS.load(Ordering::Acquire);
            if rate == 0 || channels == 0 {
                return b'B';
            }
            // SAFETY: main thread, before the first push makes the pipeline.
            unsafe { sink().audio_bypass_format(mt, true, rate, channels) };
            let props = lpcm_mode().0;
            // SAFETY: main thread, before the first push makes the pipeline.
            unsafe { sink().audio_bypass_pcm_props(mt, props) };
            log(&format!("bypass: EXPERIMENT lpcm-mode sink properties {props:#x} (1 pcm-bypass, 2 pcm-multi-ch, 4 toggle, 8 rewrite, 16 nocvt), codec {}", lpcm_mode().1));
            FORMAT_SET.store(true, Ordering::Release);
            log(&format!("bypass: PCM {channels} channels at {rate} Hz, S32LE"));
        }
        // SAFETY: main thread; `au` is readable for the call, which copies it.
        let reply = unsafe { sink().audio_bypass_push(mt, au.as_ptr(), au.len() as u32, pts) } as u8;
        if reply == b'E' {
            log("bypass: the audio pipeline refused a PCM chunk");
        }
        return reply;
    }
    if !FORMAT_SET.swap(true, Ordering::AcqRel) {
        // SAFETY: main thread, before the first push makes the pipeline.
        unsafe { sink().audio_bypass_format(mt, false, super::es_carrier::carrier_rate(), super::es_carrier::bypass_channels()) };
    }
    CHUNK.with_borrow_mut(|chunk| {
        if !super::es_carrier::expand(au, chunk) {
            log(&format!("bypass: an audio AU of {} bytes is no packed chunk; silence sent", au.len()));
            chunk.clear();
            chunk.resize(super::es_carrier::BYPASS_CHUNK, 0);
        }
        // SAFETY: main thread; `chunk` is readable for the call, which copies it.
        let reply = unsafe { sink().audio_bypass_push(mt, chunk.as_ptr(), chunk.len() as u32, pts) } as u8;
        if reply == b'E' {
            log("bypass: the audio pipeline refused a chunk");
        }
        reply
    })
}

/// An in-place seek: what is queued belongs to the old position.
pub(crate) fn flush(mt: &MainThread) {
    if ATTACHED.load(Ordering::Acquire) {
        // SAFETY: main thread, attached.
        unsafe { sink().audio_bypass_flush(mt) };
    }
}

/// Teardown: stop the pipeline, and remove the stream from the audio service on a worker, through
/// the client that registered it, which then leaves the bus.
pub(crate) fn stop(mt: &MainThread) {
    let stream = STREAM.lock().unwrap_or_else(|e| e.into_inner()).take();
    PCM.store(false, Ordering::Release);
    crate::ff::audio_convert::PCM_OUT.store(false, Ordering::Release);
    if !ATTACHED.swap(false, Ordering::AcqRel) {
        return;
    }
    // SAFETY: main thread, attached; nothing reaches the pipeline after this.
    let connected = unsafe { sink().audio_bypass_close(mt) };
    log(&format!("bypass: stopped (the sink took a buffer: {connected})"));
    let bus = BUS.lock().unwrap_or_else(|e| e.into_inner()).take();
    let (Some(stream), Some(bus)) = (stream, bus) else { return };
    let pipeline = umi_pipeline(&stream.pipeline_id);
    let disconnect = format!("{{{pipeline},{UMI_MIXER}}}");
    let unregister = format!("{{{pipeline},{UMI_ATTRIBUTE}}}");
    let ott_off = stream.pcm && lpcm_mode_full().1;
    let spawned = nj_base::task::spawn_small("bypass unregister", move || {
        let answers = bus.calls(&[("UMI/disconnect", &disconnect), ("UMI/unregister", &unregister)]);
        log_answers(&["UMI/disconnect", "UMI/unregister"], &answers);
        if ott_off {
            let ott = ott_calls(false);
            let refs: Vec<(&str, &str)> = ott.iter().map(|(m, p)| (*m, p.as_str())).collect();
            log(&format!("bypass: EXPERIMENT setDolbyOTTMode off: {:?}", bus.calls(&refs)));
        }
    });
    if !spawned {
        log("bypass: no worker for UMI/disconnect and UMI/unregister");
    }
}

const UMI_MIXER: &str = r#""source":"AMIXER","sourcePort":4,"sink":"MAIN""#;
const UMI_ATTRIBUTE: &str =
    r#""pipelineAttribute":{"sourceType":"MEDIA","sourceAttribute":"MEDIA","playFormatType":"media"}"#;

fn umi_pipeline(pipeline_id: &str) -> String {
    format!(r#""pipelineId":"{pipeline_id}","streamType":"umimedia""#)
}

/// EXPERIMENT: `/tmp/nativejelly-lpcm-mode` (debug builds), e.g. `sink=multich codec=pcm`. `sink`
/// is `bypass` (the default, Kodi's), `multich`, `both`, `none` or `multich-toggle`; `rewrite=1`
/// rewrites the format event (data-rate, 7.1 acmod) whatever the sink sets; `codec` is
/// what `tv/setQualityAttribute` reports for PCM (default `pcm`). Release builds: the defaults.
#[cfg_attr(not(feature = "devtriggers"), allow(unused_mut))]
fn lpcm_mode() -> (u32, String) {
    lpcm_mode_full().0
}

/// [`lpcm_mode`] plus `ott=1`: call audiod's `setDolbyOTTMode` (LG's Netflix path; firmware
/// `TVManager::_setDolbyOTTMode`) on before the stream connects and off when it stops.
#[cfg_attr(not(feature = "devtriggers"), allow(unused_mut))]
fn lpcm_mode_full() -> ((u32, String), bool) {
    let (mut props, mut codec, mut ott, mut rewrite, mut nocvt) = (1u32, "pcm".to_string(), false, false, false);
    #[cfg(feature = "devtriggers")]
    if let Some(text) = nj_base::devtrig::read("lpcm-mode") {
        for word in text.split_whitespace() {
            match word.split_once('=') {
                Some(("sink", "bypass")) => props = 1,
                Some(("sink", "multich")) => props = 2,
                Some(("sink", "both")) => props = 3,
                Some(("sink", "none")) => props = 0,
                Some(("sink", "multich-toggle")) => props = 2 | 4,
                Some(("codec", c)) if !c.is_empty() => codec = c.to_string(),
                Some(("ott", "1")) => ott = true,
                Some(("rewrite", "1")) => rewrite = true,
                Some(("nocvt", "1")) => nocvt = true,
                _ => {}
            }
        }
    }
    if rewrite {
        props |= 8;
    }
    if nocvt {
        props |= 16;
    }
    ((props, codec), ott)
}

/// The OTT-mode calls for `on`: under both names the method may be registered as.
fn ott_calls(on: bool) -> [(&'static str, String); 2] {
    let payload = format!(r#"{{"ottmode":{on},"atmoslocking":false,"callerId":"{}"}}"#, nj_base::paths::app_id());
    [("tv/setDolbyOTTMode", payload.clone()), ("setDolbyOTTMode", payload)]
}

/// The three calls LG's player makes when its pipeline's sound starts, for [`Stream`]: register the
/// pipeline, report the input (TrueHD as `truehd`; DTS-HD as `pcm`, which Kodi reports and which the
/// G6 passes as DTS-HD MA and DTS:X; 8 channels; Atmos), connect mixer port 4 to the main output.
fn connect_calls(stream: &Stream) -> [(&'static str, String); 3] {
    let pipeline = umi_pipeline(&stream.pipeline_id);
    let mode_codec = lpcm_mode().1;
    let codec = if stream.truehd { "truehd" } else if stream.pcm { mode_codec.as_str() } else { "pcm" };
    let channels = if stream.pcm { crate::ff::audio_convert::PCM_CHANNELS.load(Ordering::Acquire).max(2) } else { super::es_carrier::bypass_channels() };
    let immersive = if stream.truehd && stream.atmos { "atmos" } else { "none" };
    [
        ("UMI/register", format!("{{{pipeline}}}")),
        (
            "tv/setQualityAttribute",
            format!(
                r#"{{"categoryType":"audioInputInfo","requestType":"setAudioInputInfo","pipelineInfo":{{{pipeline},"resource":"AMIXER4","sourceType":"MEDIA","sourceAttribute":"MEDIA","contentType":"movie","pipelinetype":"audiovideo"}},"categoryInfo":{{"codec":"{codec}","channel":"{channels}","immersive":"{immersive}"}}}}"#
            ),
        ),
        ("UMI/connect", format!(r#"{{{pipeline},{UMI_MIXER},{UMI_ATTRIBUTE},"activate":true}}"#)),
    ]
}

fn log_answers(methods: &[&str], answers: &[Result<String, String>]) {
    for (method, answer) in methods.iter().zip(answers) {
        match answer {
            Ok(reply) => log(&format!("bypass: {method} accepted: {}", reply.chars().take(300).collect::<String>())),
            Err(why) => log(&format!("bypass: {method} refused: {why}")),
        }
    }
}

/// Called by `src/audio_bypass.c` on GStreamer's streaming thread when the first buffer reaches the
/// sink, after it configured the sink's converter and before the buffer goes on: register and
/// connect the stream. Blocking, three bus round trips, as in LG's own player.
#[no_mangle]
pub extern "C" fn nj_bypass_connect() {
    let _ = std::panic::catch_unwind(|| {
        let Some(stream) = STREAM.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
            log("bypass: first buffer with no stream armed");
            return;
        };
        let bus = match nj_platform::tv::audio_session() {
            Ok(bus) => bus,
            Err(why) => {
                log(&format!("bypass: no audio service client ({why}); the stream is not registered"));
                return;
            }
        };
        if stream.pcm && lpcm_mode_full().1 {
            let ott = ott_calls(true);
            let refs: Vec<(&str, &str)> = ott.iter().map(|(m, p)| (*m, p.as_str())).collect();
            let answers = bus.calls(&refs);
            log(&format!("bypass: EXPERIMENT setDolbyOTTMode on: {answers:?}"));
        }
        let calls = connect_calls(&stream);
        let refs: Vec<(&str, &str)> = calls.iter().map(|(m, p)| (*m, p.as_str())).collect();
        let answers = bus.calls(&refs);
        let methods: Vec<&str> = calls.iter().map(|(m, _)| *m).collect();
        log_answers(&methods, &answers);
        *BUS.lock().unwrap_or_else(|e| e.into_inner()) = Some(bus);
    });
}

#[cfg(test)]
mod tests {
    use super::{connect_calls, Stream};

    #[test]
    fn the_connect_calls_carry_the_streams_own_pipeline_id() {
        let stream = Stream { truehd: true, atmos: true, pcm: false, pipeline_id: "_abc".into() };
        let calls = connect_calls(&stream);
        let methods: Vec<&str> = calls.iter().map(|(m, _)| *m).collect();
        assert_eq!(methods, ["UMI/register", "tv/setQualityAttribute", "UMI/connect"]);
        for (method, payload) in &calls {
            let v: serde_json::Value = serde_json::from_str(payload).unwrap_or_else(|e| panic!("{method}: {e}: {payload}"));
            let id = v.get("pipelineId").or_else(|| v.pointer("/pipelineInfo/pipelineId"));
            assert_eq!(id.and_then(|v| v.as_str()), Some("_abc"), "{method}");
        }
        let quality: serde_json::Value = serde_json::from_str(&calls[1].1).unwrap();
        assert_eq!(quality["categoryInfo"]["codec"], "truehd");
        assert_eq!(quality["categoryInfo"]["immersive"], "atmos");
        assert_eq!(quality["pipelineInfo"]["resource"], "AMIXER4");
        let connect: serde_json::Value = serde_json::from_str(&calls[2].1).unwrap();
        assert_eq!((connect["sourcePort"].as_i64(), connect["activate"].as_bool()), (Some(4), Some(true)));
    }

    #[test]
    fn each_playback_gets_its_own_pipeline_id() {
        let (a, b) = (super::own_pipeline_id(), super::own_pipeline_id());
        assert_ne!(a, b);
        assert!(a.len() == 31 && a.chars().all(|c| c.is_ascii_hexdigit()), "{a}");
    }

    #[test]
    fn dts_hd_is_reported_as_kodi_reports_it_and_never_as_atmos() {
        let stream = Stream { truehd: false, atmos: true, pcm: false, pipeline_id: "_x".into() };
        let quality: serde_json::Value = serde_json::from_str(&connect_calls(&stream)[1].1).unwrap();
        assert_eq!((quality["categoryInfo"]["codec"].as_str(), quality["categoryInfo"]["immersive"].as_str()), (Some("pcm"), Some("none")));
    }
}

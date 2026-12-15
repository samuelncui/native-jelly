# Playback settings

Settings has **Video & playback** and **Audio & subtitles** pages. Quality and Direct Play
are saved on this television; language preferences are saved to the signed-in Jellyfin user on
the server and are shared with that user's other Jellyfin clients.

## Quality and Direct Play

Default quality uses the same ladder and saved preference as the player's More menu. Settings
changes apply to the next playback; the player menu retains its existing current-playback behavior.

Direct Play defaults to **Auto**, which uses device capabilities and normal routing.
**Disabled** excludes original-file playback while allowing a remux or transcode.
**Force Direct Play (advanced)** attempts original playback through supported engine paths,
overrides the saved quality and disables automatic remux/transcode fallback. It does not add
codec implementations of its own: TrueHD and the other formats the app converts to AC-3 play under
Force exactly as under Auto. It cannot guarantee that the TV accepts a stream.

Entering Force requires an explicit acknowledgement, initially focused on Cancel. The warning
names missing sound, incorrect pictures, freezes, crashes and the possibility that the app
cannot recover gracefully. It instructs the user to enable Force only if they know how to
restart the app and return to Auto. An enabled-state warning remains visible in Settings;
the quality controls explain that the saved quality is overridden. Returning to Auto or
Disabled needs no confirmation.

Audio passthrough remains the television's Digital Sound Output setting.

## Lossless audio to receiver

The audio routes are designed against four rules, in this order of concern: resample as little as
possible and never turn lossless audio lossy where it can be avoided; as few branches as possible;
one clear, uniform logic rather than a case per situation; and it has to hold on many different TV
models, not only the one it was measured on.

**Playback → Audio output** has a row per format, each with its own route (saved on this
television as `audio_output`: `truehd`, `dts`, `dtshd`, `lpcm`; each `auto`, `gst_passthrough`,
`gst_lpcm`, `tv_pcm`, `system_passthrough`, `decode_on_tv`, `convert_ac3` or `server_transcode`;
the earlier `stereo_lpcm` reads as `tv_pcm`). The rows and
the routes they offer, then **eARC multichannel rates** (stored as `audio_output.earc_rates`, the
rates in Hz; unset is 48, 96 and 192 kHz):

| Row | Routes |
|---|---|
| Dolby Digital / Digital Plus | none: the TV plays them, and its own Digital Sound Output decides whether a receiver gets them unchanged |
| Dolby TrueHD | Automatic, GStreamer, System passthrough (greyed out off webOS 6), Convert to AC-3, Server transcode |
| DTS (the core alone) | Automatic, GStreamer, System, System passthrough, Server transcode |
| DTS-HD (MA, HRA, DTS:X; by the track's profile, `metadata::Stream::is_dts_hd`) | as DTS |
| PCM (LPCM tracks) | Automatic, GStreamer, System, Convert to AC-3, Server transcode |
| eARC multichannel rates | a multi-select of 32, 44.1, 48, 88.2, 96, 176.4 and 192 kHz: OK ticks or unticks a rate and stays, Back saves |

**eARC multichannel rates** says which rates audio with more than two channels goes over eARC at:
multichannel LPCM sent by *GStreamer* to an eARC receiver is resampled to the next ticked rate up (the
highest when none is higher), and *GStreamer* on the TrueHD and DTS rows needs 192 kHz ticked (its carrier is 8
channels at 192 kHz). An LG G6 with an S80TR plays multichannel PCM at 32 kHz and the 44.1 kHz
family silent over eARC while 48, 96 and 192 kHz play (likely the 8-channel entries of its eARC
PLL table), hence the default; a set without that fault can tick every rate. Nothing ticked sends no
multichannel over eARC. Stereo, plain ARC, WOW Orchestra, the TV's speakers and the encoders are not
affected.

A choice this set can never take stays listed, greyed out with its reason under it, and OK does
nothing on it (`devcaps::unavailable`): TrueHD's System passthrough off webOS 6; DTS and DTS-HD's
System passthrough on a set with the GStreamer routes, where *GStreamer* takes its place
(the reason says so; the evidence: an LG G6 on webOS 26 mixes the PCM input the system route rides,
loud noise at 48 kHz, silence at 44.1 kHz); *System* on the DTS rows when
GStreamer's registry holds no DTS decoder (`dts_audiodec`, `omxdtsdec` or `avdec_dca` ranked above
zero); both GStreamer routes when the App's start-up check (`devcaps::readiness`, on a thread of
its own after `ff::boot`) finds one of their needs missing: GStreamer itself, the `audiosink`
class's `pcm-bypass` and `pcm-multi-ch` properties (read from the class, no element made), the
LG event functions in libaabase and libaudcommon and libpf's import of `gst_pipeline_new` (read
from the ELF files, never loaded), and a writable `/dev/lg/audio_uimc`. What another setting
fixes (no receiver, no eARC, WOW Orchestra) never greys a choice out. A stored choice that is greyed
out stays checked, says it plays as Automatic in place of its reason ("Replaced by GStreamer; plays as Automatic" for DTS System passthrough, "Not on this TV; plays as Automatic"
otherwise), and plays as
Automatic (`devcaps::playable_route`): the old DTS "on", migrated to
System passthrough, does so on a set with the GStreamer routes.

Each option's name says what happens to the track: sent unchanged, the name is only the path
(*GStreamer*, the app's own audio path; *System*, the TV, which handles it; *System passthrough*,
through the TV's output to the receiver); changed first, it starts with what the track becomes
(*Convert to AC-3*). The UI says PCM, never LPCM. One line under each option says what it does; the left description says what the row
covers and what Automatic does. A chosen route is followed as chosen. **Automatic** (`devcaps::resolve_auto`, at each playback's
start) lists the routes that can carry the track now (`devcaps::candidates`), in one fixed order for
every row, each with the channels it delivers, and takes the one delivering the most channels, the
earliest on a tie. It reads a fresh reading of the sound output, the link read beside it (the
receiver's descriptors from `getARCState`, every entry with its channels and rates), the start-up
check, and the track's channels and sample rate from the server; nothing is probed, and an unknown
reading counts as no:

| In order | Can carry the track when | Channels |
|---|---|---|
| GStreamer (TrueHD, DTS, DTS-HD: the bitstream unchanged through the app's audio path) | an eARC receiver¹ on Pass Through declares the format at the track's rate, and the rate is 48, 96 or 192 kHz (`PASSTHROUGH_RATES`: the 48 kHz family, which the 8-channel 192 kHz carrier holds), with 192 kHz ticked in eARC multichannel rates | the track's |
| System passthrough (TrueHD, DTS) | only where the GStreamer routes are not (the start-up check failed), where *GStreamer* takes its place; the evidence: an LG G6 on webOS 26 mixes the PCM input this route rides, so a receiver gets full-scale noise. TrueHD: webOS 6 with the DD+ carrier and HBR, an `external_arc` output on Pass Through, `MAT2PCM` or `TrueHD` declared. DTS and DTS-HD (the core): an `external_arc` output on Pass Through, `DTS` declared at the track's rate, and that rate 32, 44.1 or 48 kHz (`SYSTEM_DTS_RATES`: the bursts ride LG's stereo PCM input at the core's own rate, declared as `pcmInfo.sampleRate`) | TrueHD: the track's; DTS: the core's, at most 6 |
| System (DTS, DTS-HD: the bitstream unchanged to the TV, which decodes it) | unless the registry, read, holds no DTS decoder | the core's, at most 6 (the App feeds only the core) |
| GStreamer (LPCM, 1 to 8 channels: the app's PCM through its own audio path) | the start-up check passed, and either the set mixes it (`tv_speaker*`, WOW Orchestra included; at the track's rate, the set converts it), or an `external_arc` output: the channels fitted to the 2, 6 or 8 its PCM descriptors take (a downmix when that is fewer than the track's: stereo, or 7.1 into 5.1), the rate fitted (`devcaps::fit`: the rate itself when declared, else the next declared rate up, else the highest) to the rates the receiver declares for that many, past stereo also to eARC multichannel rates (`devcaps::gst_lpcm`). A receiver with no PCM descriptor takes stereo at 32, 44.1 and 48 kHz | 2, 6 or 8 (`devcaps::pcm_channels`: 1, 3, 4, 5 and 7 channels padded by position, the missing channels silent, mono on both sides) |
| System (LPCM: the app's PCM handed to the TV's player) | the start-up check passed (a set without the GStreamer routes keeps its earlier choice until this route is measured there; the owner can pick it) and the output is the TV's speakers (`tv_speaker*`, WOW Orchestra included) or an `external_arc` receiver. The app decodes the track and feeds the TV's own PCM input, declared `PCM` with `pcmInfo` (`S16LE`/`S24LE`/`S32LE` by the source's width, `stereo` or `<N>-channel`, the rate in kHz); the rate fitted to 32, 44.1 or 48 kHz (`devcaps::ac3_rate`, higher rates resampled to 48) | on the speakers the track's, fitted to 2, 6 or 8; elsewhere 2, folded in the app (the TV folds multichannel PCM to stereo there) |
| Convert to AC-3 (TrueHD, LPCM) | always (the App decodes both); the rate fitted to 32, 44.1 or 48 kHz (`devcaps::ac3_rate`: 88.2 to 192 kHz resampled to 48) | at most 6 |
| Server transcode | always; it counts no channels, so it is taken only when nothing before it can | — |

¹ The output is the `external_arc` family (WOW Orchestra's `tv_speaker_external_arc` is not),
`getARCState` says `eARC`, and the start-up check passed. Descriptor names map to formats in one
place (`sound_output::sad_names`); a format with no name there counts as not declared. The log line
`start_bufferfeed: Automatic` names the route, the channels and the rate it chose, and the player's
Info card shows them after the playback fact ("Direct Play · GStreamer · 6 ch · 48 kHz",
`crate::player::audio_output`).
**Server transcode**
refuses the track in the demuxer before any audio is fed (`ff::AUDIO_TO_SERVER`), so the open
recovery has the server convert it. The rows replaced *DTS to receiver* and *Dolby TrueHD to
receiver* (`dts_passthrough`, `truehd_passthrough`); a row the owner has not set reads as the one
it migrates from: On is System passthrough (for TrueHD on a set other than webOS 6, the AC-3
conversion it always was there), the no-root pass-through is *GStreamer*, Off is
Automatic. `devcaps::effective_caps` carries the routes in `Caps::audio_routes` and admits DTS past
the set's own decoder row when a DTS row sends it on itself, Automatic included when the readings
already in would pick a pass-through for a 48 kHz 5.1 track (the track is not known there). Many sets have no DTS decoder (a
webOS 6 C1 and an LG G6 refuse a `DTS` Load with `type=18 num=601`) and none plays TrueHD from an
app. System passthrough is used only while `com.webos.service.audio/getSoundOutput` reports an
HDMI ARC or optical output (`external_arc`, its soundbar variants such as `external_arc_sound_alive`
or `external_arc_sound_mode_sync`, or `external_optical`): on the TV's speakers the bursts would be
noise. The output is read again when each playback starts, and an output that does not answer
within about a second counts as unknown, so a switch from the receiver to the speakers since the
last playback never plays the bursts.

*GStreamer* on the TrueHD and DTS rows is the audio bypass; System passthrough takes, per title, the best of the
other three:

| Route | Carries | Needs |
|---|---|---|
| Audio bypass (*GStreamer*) | DTS-HD MA and DTS:X at full rate, TrueHD and Atmos (MAT) | chosen in the setting; works where LG's audiosink has its pass-through mode and an eARC receiver takes it (tested on webOS 26), plays silence elsewhere |
| DD+ carrier, HBR | DTS-HD MA and DTS:X at full rate, TrueHD and Atmos (MAT) | webOS 6, and `/dev/earc_route` from the HBR install (this page's row, or the companion app) on a rooted TV |
| DD+ carrier, 192 kHz | DTS-HD MA up to ~6 Mb/s per frame (larger frames send their core) | webOS 6, and a receiver LG passes Dolby Digital Plus through to |
| PCM core | the DTS 5.1 core | any receiver on ARC/eARC or optical |

Without the bypass or HBR, TrueHD keeps the on-TV AC-3 conversion (`ff_audio_convert.rs`). The
rows can be forced for one boot of a debug build with `/tmp/nativejelly-passthrough` (not saved),
comma-separated `row=route` pairs as stored (`truehd=gst_passthrough,dtshd=server_transcode`), or
the earlier words: `dts` / `truehd` for System passthrough, `dts-bypass` / `truehd-bypass` for
*GStreamer*, `lpcm-bypass` for *GStreamer* on the PCM row, so a pipeline case reaches these
routes without the Settings page; `earc_rates=44100,48000,96000` (or `earc_rates=none`) in the
same file sets eARC multichannel rates for that boot, also unsaved. *GStreamer* sends an LPCM track through the same
audiosink as multichannel PCM (interleaved 32-bit, 2.0, 5.1 or 7.1, as Kodi's xbmc/xbmc#30556 does
PCM) instead of the AC-3 conversion: at the source's rate, or resampled by the bundled
libswresample (64-tap filter, phase shift 14, cutoff 0.95) to the rate Automatic fitted; a track
in another layout is padded by position (a track that names no layout takes FFmpeg's default for
its count: 2.1, 4.0, 5.0, 6.1). Without libswresample a track that needs resampling is refused
before any audio is fed, so the open recovery converts it on the server. The sink takes it with
`pcm-multi-ch` (LG's Netflix property), not Kodi's `pcm-bypass` (its Stadia one): under WOW
Orchestra `pcm-bypass` reached the soundbar 15–23 dB down with the centre nearly gone, while
`pcm-multi-ch` matched LG's own AC-3 channel for channel; on eARC and the TV's speakers both
played. `pcm-multi-ch` sets no wire-order flag, so a PCM bypass's format event is rewritten
whatever it carries (data rate, 7.1 channel mode), or an eARC receiver is told 48 kHz and plays
other rates silent. On an LG G6, PCM at 32 to 192 kHz played on eARC, under WOW Orchestra and on
the TV's speakers, and 2.0, 5.1 and 7.1 reached the eARC output as PCM (output type `2,1,2`,
`2,1,6`, `2,1,8`), also after a pause and a seek. The centre and LFE were placed by a per-channel
tone test; where the receiver puts the left and right surrounds was not verified.

**The audio bypass** (`player/bypass.rs`, `src/audio_bypass.c`), after Kodi's webOS passthrough
([xbmc/xbmc#30556](https://github.com/xbmc/xbmc/pull/30556)). The title's Load declares no audio
(`needAudio:false`), so Starfish plays the picture alone, and the app plays the sound through LG's
`audiosink` in a GStreamer pipeline of its own, in the same process as Starfish's: `appsrc !
audiosink mixer=true index=4 lipsync=true pcm-multi-ch=true` with IEC 61937 caps at 8 channels x
192 kHz (`codec-str=mat`). The demuxer packs the track as for the DD+ carrier (TrueHD as MAT, DTS,
a core alone or with its HD extension, as type IV, both on the 8-channel carrier) and queues each 32 ms chunk as an audio-lane AU, which the
pump hands to the bypass instead of Starfish's `Feed`. The executable exports `gst_pipeline_new`, so
libpf's call binds there and the newest pipeline libpf made is the Load's: the bypass runs on that
pipeline's clock and base time, and times each buffer by its feed timestamp in the running time of
the segment on Starfish's video sink, so priming, pacing, pause and seek move sound and picture
together. When the first buffer reaches the sink, the bypass sets the sink's new sample-rate
converter to the carrier's format (`PCMCVT_SET_ALLFMT` through `/dev/lg/audio_uimc`) and registers
the stream with the audio service as LG's own player does (`UMI/register`,
`tv/setQualityAttribute` with codec `truehd` or `pcm`, and immersive `atmos` for a TrueHD track
whose profile names Atmos, without which the soundbar shows Dolby Audio; `UMI/connect`, all in the
`default.permission` group), through one bus client under a name in `com.webos.avconnector.*`
that it keeps until the stream is removed: the service aborts on a nameless caller and drops a
pipeline as soon as the client that registered it leaves the bus. Buffers are silenced until the
eARC output stops mixing, and the stream is disconnected and unregistered at the end. The executable also exports `module_appsrc_push_event`,
LG's audiosink format event, and rewrites it as Kodi does while a bypass runs (always for PCM,
for the bitstream when it carries LG's wire-order flag). Unlike Kodi, the app
writes no ALSA control: the eARC output type (`Sndout EARC Outputtype`) is only read. After a
bypass it stays in pass-through (`2,6,0,0,0` after TrueHD, `2,1,8,0,0` after DTS) and the soundbar
shows no signal until the next playback sets it; the E-AC-3 and AAC playbacks after one played
normally. Picture and sound share one clock, base time and latency (both pipelines answered 475 ms):
buffers reach Starfish's video sink about 40 ms ahead of their running time and LG's audiosink,
which holds about 250 ms itself, about 225 ms after it, up to about 460 ms right after a seek, both
before the 475 ms at which they are rendered. The event log's `bypass: sync:` lines carry the
audio side and both latencies; the picture was not measured against the sound in the room, as the
test set's screen stays off.

It runs whenever the setting chooses it, with no firmware, capability or sound-output check and no
automatic fallback: on a set or receiver that cannot take it the title plays without sound, the
event log's `bypass:` lines say how far it got (the sink's pass-through properties, the eARC output
type, the converter device and the audio service's answers are logged once), and the owner sets
the default back. One build serves every version: the exported hooks only forward when no bypass
runs, `module_appsrc_push_event` (which LG's libaabase defines on webOS 22, 23, 24 and 26 in the firmware symbol records) by a branch that
leaves the caller's registers and stack as they were, since its signature is known only from webOS
25/26. Tested on an LG G6 (webOS 26, release 11.2.0) with an LG soundbar on eARC: TrueHD
Atmos showed as Dolby Atmos, DTS-HD MA and a DTS core alone as DTS and DTS:X as DTS:X, each heard by
a microphone, also after a pause and a seek, when the soundbar locked again within about 0.6 s of
the picture resuming.

**dts_restore_plus on newer TVs (issue #50, unverified).** On the webOS 25/26 sets it targets,
[dts_restore_plus](https://github.com/josippapez/dts_restore_plus) adds its own DTS decoder to LG's
GStreamer pipeline and binds its own `/etc/gst/gstcool.conf`, which names its decoder switch
`adecswitch`. `devcaps::dts_restore_active` detects that line and the boot log says so. LG's own DTS
decoders stay ranked 0 there, so without more the app still converts DTS on the server. Whether
dts_restore_plus's decoder also serves this app's buffer-stream feed (and not only LG's own player)
has not been seen on a set, so the app keeps DTS for it only under the `dtsrestore` developer trigger
(`/tmp/nativejelly-dtsrestore`, a debug build). A set whose own DTS decoder LG ranks in, such as the
C3 on webOS 11.2 (`dts_audiodec=290`), is unaffected.

**The PCM core.** The app packs each DTS core frame into an IEC 61937 burst (as FFmpeg's `spdif`
muxer does) and declares the stream `PCM` with `pcmInfo` S16LE stereo at the core's own rate (32,
44.1 or 48 kHz, from the track's sample rate; 48 when the track's rate is unknown or another).
LG allocates a PCM decoder instead, and a receiver set to passthrough sees DTS. Only the 5.1 core is
sent, so the receiver shows DTS, not DTS-HD MA. A core that does not fit the burst period (1536 kb/s
at 512 samples per frame needs 2044 of 2040 bytes), or whose rate is not the declared one, is
refused before any audio is fed, so the open recovery converts it on the server.

**The DD+ carrier** (`player/es_carrier.rs`). LG's own audio library (liblxa, with libkadaptor and
libpf) runs inside this process, and for a Dolby Digital Plus title it packs each E-AC-3 frame into
an IEC 61937 burst and writes it into LG's ES renderer (`ioctl(fd, 0x40285207, arg)`, word 8 = 1),
from where LG's eARC pass-through sends it untouched. The app declares a DTS or TrueHD title as
`AC3 PLUS`, feeds a silent 384-byte E-AC-3 frame every 32 ms on contiguous timestamps, and packs the
real track into IEC 61937 bursts: DTS-HD as type IV (three 512-sample frames per carrier frame),
TrueHD as MAT (type 22, a port of FFmpeg 9.0's `spdif` muxer, matched byte for byte in a test).
`src/es_swap.c` exports `ioctl` from the executable, so libkadaptor's call lands there first. Only
while a playback has armed the carrier (`nj_es_armed`) does it read the argument: each ES write is
pointed at the next queued chunk, and the argument's buffer and size words are put back after the
syscall, so liblxa reads back the block it passed. With the carrier off, or on any firmware but the
webOS 6 the write was measured on, the hook forwards every call untouched. LG keeps timing, A/V
sync, pause and seek exactly as for a DD+ title. A write the renderer refuses (`-1`, buffer full) is
retried by liblxa with the same chunk. If LG makes no ES write by the 75th picture, its DD+ route is
not in pass-through on this output: the carrier is switched off for the app run and the title
reloads at the same position on the PCM core or the AC-3 converter. Only titles with video reach
this engine (a direct play needs a video track), so the picture count always advances.

**HBR** (8 channels at 192 kHz, 4x the stereo carrier) is what TrueHD and full-rate DTS-HD need. LG
never opens it for an app. On rooted TVs the `earc_route` kernel module of
[dts_restore_plus](https://github.com/josippapez/dts_restore_plus) can: while a process holds its
lease, it makes LG configure the eARC link as 8 channels at 192 kHz. Native Jelly does not ship or
install the module; it only uses a lease node something else has put in its sandbox. DTS Enabler
2.86.9+ ships the module with these hooks (off until `es_out`/`es_ch`/`es_rate` are set) but no
app opt-in, so that something is still the same installer
(`companion/hbr/nativejelly-hbr.sh`), run as root through Homebrew Channel's `exec` either by the
companion app in `companion/hbr/` (Native Jelly HBR) or, on explicit request, by Native Jelly itself:
with a TrueHD, DTS or DTS-HD row on System passthrough, on webOS 6, the Playback page shows *Atmos, TrueHD and DTS:X (root)*, and
*Download and install* (after a confirmation) downloads the module and loader from this repository
at a pinned commit, refuses them unless their SHA-256 values match the ones compiled in, and runs
the installer, which checks its root-owned copies against the same values before loading anything
(`player/hbr_support.rs`). It installs the module, its boot hook and the node
(`/dev/earc_route`), opened only when `/sys/dev/char/<major>:<minor>/uevent` names `earc_route`,
because its number changes per load. During a playback the app writes `2` to the node and writes
4x larger bursts, and closes it when playback ends. Without the node nothing changes. Tested on an
LG C1 (webOS 6) with a Sony STR-DN1080 (DTS-HD MA, DTS:X and TrueHD Atmos with picture) and with an
LG soundbar on eARC.

## Jellyfin user preferences

**Audio & subtitles** edits the four playback fields of the signed-in user's Jellyfin
`UserConfiguration` (`jf/preferences.rs`, issue #41):

| Row | Field | Options |
|---|---|---|
| Preferred audio language | `AudioLanguagePreference` | No preference, or one of the server's languages |
| Subtitles | `SubtitleMode` | As the file marks them (`Default`), When audio isn't in the subtitle language (`Smart`), Always, Only forced subtitles (`OnlyForced`), Off (`None`) |
| Subtitle language | `SubtitleLanguagePreference` | No preference, or one of the server's languages |
| Default audio track | `PlayDefaultAudioTrack` | Play the file's default track, or Prefer my audio language |

The values live on the server, per user, so every Jellyfin client of that user shares them, and
nothing is stored on the television. Playback reads them from `/Users/Me` at each start
(`Jf::language_prefs`), so a save applies from the next playback.

A load reads `GET /Users/Me` (its `Id` must be the signed-in user, or the answer is refused as
stale) and `GET /Localization/Cultures`. The languages are the server's list, keyed by
`ThreeLetterISOLanguageName` (`eng`, `fre`): the codes the server stores and reports on a stream,
and the list jellyfin-web's settings page offers. A stored code the server no longer lists stays
visible and selected.

`POST /Users/Configuration?userId=` replaces the WHOLE configuration, so a save reads
`/Users/Me` again, changes only the field picked, and sends every other field back as the server
gave it. If the four fields no longer match what the page showed (another client changed them),
the save is refused as stale and the page reloads instead of overwriting a change nobody saw. A
pick of the value already checked sends nothing. Confirmed values stay authoritative if a save
fails; the page offers Retry. A request captured under one sign-in cannot be saved under another.

Jellyfin has no forced-subtitle preference beside the mode, so the Plex-era *Forced subtitles*
row is gone; `OnlyForced` is a Subtitles mode.

## Verification boundary

Host tests drive the load and save against a fake server (`jf/preferences_tests.rs`). A real
user's preferences must not be changed as part of verification: use a throwaway user on a test
server.

Host tests cannot establish DTS sound, synchronization, resource allocation or DTS-HD core
acceptance. Those require the synthetic DTS fixture and server-backed playback on the television.
A muted device run proves pipeline behavior, not audible output.

A DTS track is judged by the core it is fed as, not by its declared width. Every DTS stream is
fed as its core (`ff::dts_core_packet`), and a DTS core is at most 5.1, so a decoder whose table
row takes six channels is offered any DTS source, DTS-HD MA 7.1 included
(`devcaps::fed_audio_channels`, `devcaps::source_channel_ceiling`); a narrower DTS row or a learned
refusal still bounds it, and a track with no usable channel count still converts. The demuxer proves
the claim per packet: it reads the core's own AMODE and LFE bits (`ff::dts_core_channels`) and a
core wider than 5.1 refuses the native feed, before any audio is fed, as an unsupported header
that the open recovery converts on the server.

### Implementation verification — 2026-09-27

- `make check` passed: default and hostsim Rust suites, feature checks, native helpers and the
  Python harness. After the final initial-load focus correction, all ten composed Settings
  tests passed, including load/retry focus, save focus, and Force confirmation/cancellation.
- Shipping-feature check (`--no-default-features`, `CARGO_INCREMENTAL=0`), ARM cross-build,
  ELF assertions, and the supported firmware loader matrix passed. No new FFI was introduced.
- All three committed replay anchors were freshly recorded after the state-shape change and
  passed both Targets and Resolve: six runs, every difference counter zero. The alphabet adds
  only source-backed Direct Play enum values and fixed Settings copy.
- Simulator: full account language picker, initial focus, regional-code save to the mock,
  warning with Cancel selected, and persistent Force/quality-override presentation inspected.
- LG webOS 4.10.2 debug install: Force warning and persistent enabled-state copy captured and
  inspected. A server-backed H.264/AC3 case passed while Force was persisted, using the managed
  Guest test identity. Direct Play was then returned to Auto.
- Native H.264/DTS 5.1 synthetic playback passed all pipeline assertions, including declaration,
  video binding, clock progress, displayed frames and in-place seeking.
- DTS-HD MA 5.1 core playback passed the same assertions using a temporary interoperability
  fixture. The public source sample's truncated tail was removed before looping its valid first
  3.4 seconds; every one of the resulting 5,532 audio packets contained a complete core. The
  malformed packet guard remains intact. The sample media is not distributed in this repository.

The television remained muted with its panel off. These results do not claim audible output
verification, and no real Plex account language preferences were written. The throwaway-account
PMS propagation measurement was never made, and is moot since #41: the page no longer writes plex.tv.

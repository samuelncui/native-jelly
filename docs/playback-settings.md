# Playback settings

Settings has **Video & playback** and **Audio & subtitle languages** pages. Quality and Direct Play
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

## Audio routes

The audio routes are designed against four rules, in this order of concern: resample as little as
possible and never turn lossless audio lossy where it can be avoided; as few branches as possible;
one clear, uniform logic rather than a case per situation; and it has to hold on many different TV
models, not only the one it was measured on.

**Playback → Audio output** has a row per format, each with its own route, then the
E-AC-3 bitrate, the eARC multichannel rates and, where liblxa is, the HBR Plugin. Saved on this
television as `audio_output`: `truehd`, `dts`, `dtshd`, `lpcm`, each one of `gst_passthrough`,
`liblxa_hbr`, `liblxa`, `decode_on_tv`, `passthrough`, `gst_lpcm`, `tv_pcm`, `convert_eac3`,
`convert_ac3`, `server_transcode` (the earlier `stereo_lpcm` reads as `tv_pcm`); `eac3_rate`
(`high` or `standard`); `earc_rates` (the rates in Hz; unset is 48, 96 and 192 kHz). There is no
automatic choice: a chosen route is followed as chosen.

| Row | Routes, in order (label on that row) | Default |
|---|---|---|
| Dolby Digital / Digital Plus | System only: the TV plays them, and its Digital Sound Output decides whether a receiver gets them unchanged | System |
| Dolby TrueHD | GStreamer, liblxa + HBR Plugin, PCM via GStreamer, PCM via System, Convert to E-AC-3, Convert to AC-3, Server transcode | Convert to AC-3 |
| DTS (no HD extension) | GStreamer, liblxa, System, Passthrough, PCM via GStreamer, PCM via System, Convert to E-AC-3, Convert to AC-3, Server transcode | System |
| DTS-HD (MA, HRA, DTS:X; by the track's profile, `metadata::Stream::is_dts_hd`) | GStreamer, liblxa + HBR Plugin, PCM via GStreamer, PCM via System, Core via liblxa, Core via System, Core via Passthrough, Convert to E-AC-3, Convert to AC-3, Server transcode | Core via System |
| PCM / FLAC / ALAC | GStreamer, System, Convert to E-AC-3, Convert to AC-3, Server transcode | Convert to AC-3 |

The defaults are what the app did before the rows existed. The label names what happens to the
track (`appkit::track_menu::audio_route_label`): unchanged, only the path (*GStreamer*, the app's
own audio pipeline; *liblxa*, LG's Dolby Digital Plus pass-through; *System*, the TV's decoder;
*Passthrough*, the TV's sound output to the receiver); changed first, what it becomes (*Core via*,
*PCM via*, *Convert to*). The UI says PCM, never LPCM.

**Greyed out.** A route needs some of four abilities of the TV (`devcaps::needs`, one judgement
`devcaps::unmet`): *GStreamer* (both GStreamer routes: the start-up check `devcaps::readiness`
finds GStreamer, the `audiosink` class's `pcm-bypass` and `pcm-multi-ch` properties, the LG event
functions in libaabase and libaudcommon, libpf's import of `gst_pipeline_new` and a writable
`/dev/lg/audio_uimc`), *liblxa* (LG's liblxa sound stack, told by its GStreamer sink plugin, see
the DD+ carrier, and no fallback this app run), *HBR Plugin* (the `earc_route` lease node in the
sandbox) and *DTS decoder* (`devcaps::dts_decoder_from`: `DTS` in the TV's codec table, no
refusal of a DTS Load stored for this firmware build, of any width, and the TV's decoder registry
not saying otherwise). The table alone is not trusted where LG's decoder family is registered:
there a set with no DTS decoder among the registered ones (`dts_audiodec`, `omxdtsdec`,
`avdec_dca`) has none. The start-up check reads both: the family by its `aac_audiodec`, which it
always registers. An LG G6 is the case: its table
(`/etc/umediaserver/device_codec_capability_config.json`, dated 2018-03-09, still listing DRA,
RA6 and Vorbis) lists `dts`, while its `lgaudiodec` (`/usr/lib/gstreamer-1.0/libgstlgaudiodec.so`)
registers `aac`, `ac3`, `ac4`, `adpcm`, `amr`, `flac`, `iamf`, `mpegh`, `opus`, `pcm` and `vorbis`
decoders and no DTS one, and its pipeline answers a `DTS` Load with `type=18 num=601`; *System*
and *Core via System* read as unavailable there from the first start. A set whose registry has no
such family (another sound plugin family, older webOS) keeps the table and the stored refusals,
as main does. A dts_restore_plus trusted by the `dtsrestore` trigger (below) counts as a DTS
decoder: it decodes through its own switch, which the registry does not list under those names. A 601 does not name the audio, so it is stored only on proof
(`route::open_recovery`): the server's transcode rescued the play with the video copied and only
the audio converted, and that Load showed its first picture; two such rescues on one firmware
build (`LEARNED_REFUSAL_PROOFS`) apply it. A route that lacks one stays listed,
greyed out, and OK does nothing on it; the panel beside the list says what the focused route does
and lists its conditions, each ticked or crossed. A row already set to a greyed-out route keeps
it, its value greyed, and plays that format through the server's transcode
(`devcaps::playable_route`). What another setting decides (the sound output, Digital Sound Output,
the receiver's formats, WOW Orchestra) never greys a route; the panel names it as a condition.

**What each route does**

- *GStreamer*: TrueHD, DTS and DTS-HD go out unchanged in the audio bypass (below); a DTS row's core
  rides a 2-channel carrier at four times its rate (176.4 kHz for 44.1, 192 kHz for 48), DTS-HD and
  TrueHD the 8-channel 192 kHz one. On the PCM row, and as *PCM via GStreamer* on the others, the
  app decodes the track (FFmpeg's `dca` for DTS, its lossless layers included) and sends PCM
  through the same audiosink.
- *liblxa + HBR Plugin*: the whole TrueHD or DTS-HD frame on the DD+ carrier with HBR. *liblxa* and
  *Core via liblxa*: the DTS core alone on the DD+ carrier, no lease.
- *System*, *Core via System*: the track to the TV's DTS decoder, the core alone.
- *Passthrough*, *Core via Passthrough*: the DTS core as IEC 61937 bursts in the TV's PCM input (the
  PCM core, below), only while the sound output is a receiver.
- The routes through the TV's own output (*Passthrough*, *Core via Passthrough*, *liblxa*, *Core via
  liblxa*, *liblxa + HBR Plugin*) send DTS on only while the sound goes to a receiver; elsewhere the
  TV's decoder gets the track. So DTS is declared to the server past the TV's codec table for them
  only while the output is a receiver (`devcaps::dts_through_tv_output`), judged on the last
  reading, as main does: the first play after the output changes may be transcoded. The engine
  judges again on a fresh reading at the start. The output is read only when such a route is
  chosen. TrueHD on *liblxa + HBR Plugin* away from a receiver is converted to AC-3 in the app.
- *PCM via System* (*System* on the PCM row): the app decodes the track and feeds the TV's own PCM
  input, declared `PCM` with `pcmInfo` (`S16LE`/`S24LE`/`S32LE` by the source's width, 24-bit for a
  decoded bitstream; `stereo` or `<N>-channel`; the rate in kHz).
- *Convert to E-AC-3*, *Convert to AC-3*: the app decodes the track and encodes it, declared
  `AC3 PLUS` or `AC3`.
- *Server transcode*: the format is not declared to the server. The device profile is built in one
  pass over the audio format table (`devcaps::AUDIO_FORMATS`, one entry per codec and profile set,
  each with its row): a codec none of whose formats is declared is dropped
  (`Caps::without_server_formats`), and one declared in part stays listed with a CodecProfile
  naming its declared format's tracks by `AudioProfile` (`Caps::partly_declared_audio`). DTS is the
  one such codec: with only the DTS-HD row on the server the DTS-HD profiles are refused, with only
  the DTS row there only they are taken. A row set to a route this TV lacks counts as the server's,
  as playback follows it. Should the server still send such a
  track, the demuxer refuses it before any audio is fed (`ff::demux`'s `audio_to_server`), so the server
  converts it. A conversion's audio list (`Capabilities::conversion_audio_codecs`) is what the TV
  plays under these rows, E-AC-3, AC-3 and AAC first (the table's `transcode_rank`); a row on the
  server takes its codec off it, so the server never copies such a track through. What the server
  then copies or encodes is read from the stream that arrives, and the Load is declared from it.

**Fitting** (`route::audio_output::fit`: the value if offered, else the next one up, else the highest; 1, 3, 4,
5 and 7 channels padded by position to 2, 6 or 8, the missing channels silent, mono on both
sides). *PCM via GStreamer* on the TV's own mix (`tv_speaker*`, WOW Orchestra included) goes at the
track's rate; to an `external_arc` receiver its channels are fitted to the 2, 6 or 8 the receiver's
PCM descriptors take (a downmix when fewer: stereo, or 7.1 into 5.1), its rate to the rates they
declare for that many and, past stereo, to the ticked eARC multichannel rates; with none ticked it
folds to stereo (`route::audio_output::gst_lpcm`). *PCM via System* goes with the track's channels on the TV's
speakers, the receiver's PCM channels on an eARC or ARC receiver, stereo elsewhere, at 32, 44.1 or
48 kHz (`route::audio_output::tv_pcm`; higher rates to 48). *Convert to AC-3* takes the track's rate fitted to
32, 44.1 or 48 kHz (`route::audio_output::ac3_rate`), at most 5.1, 640 kb/s. *Convert to E-AC-3* always goes at
48 kHz, at most 5.1, at the E-AC-3 bitrate: 2 Mb/s (three-block frames) or 1 Mb/s (the standard
six-block frames every decoder takes). The app resamples with the bundled libswresample (64-tap
filter, phase shift 14, cutoff 0.95) and dithers only a 16-bit output whose samples it changed.
PCM's fit reads, at the start, the sound output and the receiver's descriptors, both from a round
of readings asked for then (waiting up to 1.2 s for it). Each round reads the receiver first
(`getSystemSettings`, `getARCState`) and the output last, so the output's answer stands for the
pair; the cost is that the output's answer waits for the two receiver calls, tens of milliseconds
as a rule, and at worst a start takes the output as unknown. The eARC state is not read for the
fit. An unknown output counts as neither the speakers nor a receiver: *PCM via System* goes in
stereo and *PCM via GStreamer* as the track is, padded. A receiver with no descriptors read, or
none for PCM, takes stereo at 32, 44.1 and 48 kHz. A set whose sound output cannot be read (no bus
registration, or `getSoundOutput` refused) answers every later request at once as unknown, and so
does the host simulator.

**eARC multichannel rates** (the row reads *eARC rates*; a multi-select of 32, 44.1, 48, 88.2, 96,
176.4 and 192 kHz: OK ticks or unticks a rate and stays, Back saves; the row lists up to three
ticked rates and more as the lowest to the highest with how many, "32–192 kHz (7)") says which rates audio with more than two channels goes
over eARC at. An LG G6 with an S80TR plays multichannel PCM at 32 kHz and the 44.1 kHz family silent
over eARC while 48, 96 and 192 kHz play (likely the 8-channel entries of its eARC PLL table), hence
the default; a set without that fault can tick every rate. Stereo, plain ARC, WOW Orchestra, the
TV's speakers and the encoders are not affected.

**Migration.** The rows replaced *DTS to receiver* and *Dolby TrueHD to receiver*
(`dts_passthrough`, `truehd_passthrough`). At the first boot each row the owner has not set is
written once as its earlier setting reads on this TV, so a later plugin or firmware never moves it
(`Session::with_audio_output_migrated`): DTS On is *liblxa* where liblxa is (DTS-HD *liblxa + HBR
Plugin* with the plugin, else *Core via liblxa*), otherwise *Passthrough*; TrueHD On is *liblxa +
HBR Plugin* with the plugin, otherwise *Convert to AC-3*; the no-root pass-through is *GStreamer*;
Off is the default. The PCM row never reads them. An earlier fork build's `system_passthrough`
migrates as On on its own row, and a stored route the row does not offer as unset.

**What the owner sees and the log.** During playback the Info card shows three lines under its
tag row: *Audio track* (the source's codec, channels and rate), *Audio output* (the route by its
row's label; *System* for a track no row covers) and *Output format*, written like the track, from
the pipeline's own state (`player::audio_format`): the converter's output, a DTS core's own header,
or the demuxed stream as it is, the server's transcode included. The event log has, at boot,
`audio routes: truehd=… dts=… dtshd=… lpcm=… eac3_rate=… earc_rates=…` by the stored names, a
`settings: audio routes migrated` line with each moved row's value before and after, and for each
playback `start_bufferfeed: audio route …` and `audio out: <codec> <channels> ch <rate> Hz`.

**Debug triggers** (a debug build, for one boot, never saved): `/tmp/nativejelly-passthrough` holds
comma-separated `row=route` pairs as stored (`truehd=gst_passthrough,dtshd=server_transcode`),
`eac3_rate=high|standard` and `earc_rates=44100,48000,96000` (or `earc_rates=none`).
`/tmp/nativejelly-settings` opens `advanced-audio`, `picker-audio-dolby`, `picker-audio-truehd`,
`picker-audio-dts`, `picker-audio-dtshd`, `picker-audio-lpcm`, `picker-eac3-rate`,
`picker-earc-rates` or `picker-hbr-plugin`.

**How the bitstream routes reach the receiver**

| Route | Carries | Needs |
|---|---|---|
| Audio bypass (*GStreamer*) | DTS-HD MA and DTS:X at full rate, TrueHD and Atmos (MAT), a DTS core | LG's audiosink with its pass-through mode and an eARC receiver that takes it (tested on webOS 26); silence elsewhere |
| DD+ carrier, HBR (*liblxa + HBR Plugin*) | DTS-HD MA and DTS:X at full rate, TrueHD and Atmos (MAT) | liblxa, and `/dev/earc_route` from the HBR Plugin on a rooted TV |
| DD+ carrier, 192 kHz stereo (*liblxa*, *Core via liblxa*) | the DTS core | liblxa, and a receiver LG passes Dolby Digital Plus through to |
| PCM core (*Passthrough*, *Core via Passthrough*) | the DTS core | any receiver on ARC/eARC or optical |

*GStreamer* on the PCM row, and *PCM via GStreamer*, send PCM through the same
audiosink as multichannel PCM (interleaved 32-bit, 2.0, 5.1 or 7.1, as Kodi's xbmc/xbmc#30556 does
PCM) instead of the AC-3 conversion: at the source's rate, or resampled by the bundled
libswresample to the fitted rate; a track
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
192 kHz (`codec-str=mat`), or 2 channels at four times the core's rate for a DTS row's core (not
yet measured on a TV). The
demuxer packs the track as for the DD+ carrier (TrueHD as MAT, DTS-HD with its HD extension as type
IV on the 8-channel carrier; a DTS row's core on the 2-channel one) and queues each 32 ms chunk as
an audio-lane AU, which the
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

It runs whenever the row chooses it and the TV has the GStreamer ability, with no sound-output
check and no fallback: on a receiver that cannot take it the title plays without sound, the event
log's `bypass:` lines say how far it got (the sink's pass-through properties, the eARC output type,
the converter device and the audio service's answers are logged once), and the owner picks another
route. One build serves every version: the exported hooks only forward when no bypass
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
real track into IEC 61937 bursts: DTS as type IV (three 512-sample frames per carrier frame), the
whole frame on the 8-channel HBR carrier and every frame's core alone on the 2-channel one (the
carrier's width decides, so a receiver never sees the stream switch between the two), TrueHD as MAT (type 22, a port of FFmpeg 9.0's `spdif` muxer, matched byte for byte in a test).
`src/es_swap.c` exports `ioctl` from the executable, so libkadaptor's call lands there first. Only
while a playback has armed the carrier (`nj_es_armed`) does it read the argument: each ES write is
pointed at the next queued chunk, and the argument's buffer and size words are put back after the
syscall, so liblxa reads back the block it passed. With the carrier off the hook forwards every
call untouched. The 40-byte argument layout was measured on webOS 6 only (an LG C1); another TV with
liblxa is trusted on these checks together, not on a version list: the request code encodes a
40-byte argument, word 8 is 1 (the ES renderer), the write is 24576 bytes, and the hook is armed
only while a title declared `AC3 PLUS` plays, when no PCM reaches the ES renderer (a 48 kHz
8-channel PCM block is also 24576 bytes). Word 0 is not read to check the content: with another
layout it need not be a pointer.

liblxa is found by LG's GStreamer sink plugin, stat only, nothing loaded (`es_carrier::liblxa_from`),
in this order, the first answer deciding: `/usr/lib/gstreamer-1.0/libgstlxaudiosink.so` (yes), else
`/usr/lib/gstreamer-1.0/libgstlgaudiosink.so` (no), else a `liblxa.so*` in `/usr/lib` or `/lib`
(yes). The order and the facts behind it are from PlxNative
([GLinnik21/plx-native#1093](https://github.com/GLinnik21/plx-native/pull/1093),
`devcaps::AudioStack`):
- Read from 19 unpacked firmware images (2016–2025): each carries exactly one LG sink plugin
  family. `libgstlxaudiosink.so` is the liblxa stack, on 2019–2021 LG chips. `libgstlgaudiosink.so`
  is on the 2022/23 OLEDs after their webOS 11 update and on the 2024 and 2025 sets, which render
  in that sink. In every image `liblxa.so.2` is in the BSP partition (`/mnt/bsppart/bsp/usr/lib`,
  found through `ld.so.conf`), not under `/usr/lib`.
- Measured on one set only: a running webOS 4.10 set nonetheless answers a stat of
  `/usr/lib/liblxa.so.2`. The runtime layout is not the image's, so the plugin is the sign and the
  library only the fallback.
- Inferred, not read from an image: the 2022/23 OLEDs before webOS 11 run liblxa. The
  `tools/fwcompat.py` inventories carry `liblxa.so.2.0.0` for webOS 7.4.0, 8.3.0 and 9.2.0 and hold
  no plugin, so a set there is decided by the fallback.

The carrier was measured on a webOS 6 LG C1. What this detection reads on that C1 at run time has not
been checked on the set. LG keeps timing, A/V
sync, pause and seek exactly as for a DD+ title. A write the renderer refuses (`-1`, buffer full) is
retried by liblxa with the same chunk. If LG makes no ES write by the 75th picture, its DD+ route is
not in pass-through on this output, or its writes are not the ones the carrier knows: liblxa
reads as unavailable for the app run and the title reloads at the same position, so a row on a
liblxa route plays through the server's transcode. Only titles with video reach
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
where liblxa is, the Audio output page shows the *HBR Plugin* row, and *Install* (greyed out
until Homebrew Channel's `getConfiguration` reports the TV as rooted; it asks for a confirmation) downloads the module and loader from this repository
at a pinned commit, refuses them unless their SHA-256 values match the ones compiled in, and runs
the installer, which checks its root-owned copies against the same values before loading anything
(`player/hbr_support.rs`). The installer runs `boot` before it writes the boot hook: when the
loader refuses (its kernel check, for a kernel the module was not built for), it removes what it
copied and reports the loader's reason, so nothing is left on the TV. It installs the module, its boot hook and the node
(`/dev/earc_route`), opened only when `/sys/dev/char/<major>:<minor>/uevent` names `earc_route`,
because its number changes per load. During a playback the app writes `2` to the node and writes
4x larger bursts, and closes it when playback ends. Without the node nothing changes. Tested on an
LG C1 (webOS 6) with a Sony STR-DN1080 (DTS-HD MA, DTS:X and TrueHD Atmos with picture) and with an
LG soundbar on eARC.

## Jellyfin user preferences

**Audio & subtitle languages** edits the four playback fields of the signed-in user's Jellyfin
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

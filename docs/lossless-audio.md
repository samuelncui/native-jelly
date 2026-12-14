# Lossless audio to a receiver

Many LG televisions cannot decode DTS, and none plays Dolby TrueHD from an app. With an AV receiver
or soundbar, Native Jelly can send these soundtracks to it unchanged, and the receiver decodes them.

**Turn it on**

1. Connect the receiver by HDMI eARC/ARC or optical, and make it the TV's sound output
   (*Settings → Sound → Sound Out*).
2. Set *Settings → Sound → Advanced Settings → Digital Sound Output* to **Pass Through**.
3. In Native Jelly, open *Settings → Video & playback*. Under **Audio output** each format has a
   row (Dolby TrueHD, DTS, DTS-HD, LPCM); choose how it leaves the app, or leave it on
   **Automatic**, which picks the lossless route when the TV and receiver take it (for each row's
   order, see `docs/playback-settings.md`). Dolby Digital and Dolby Digital Plus follow the TV's own
   Digital Sound Output.

**System passthrough** sends the soundtrack through the TV's own sound output, and is used only
while the sound goes to a receiver: the output is checked again at the start of every playback, as
on the TV's own speakers these bitstreams would be loud noise.

**GStreamer passthrough** (and **LPCM via GStreamer** for LPCM) plays the soundtrack unchanged
through the TV's own audio output, in a pipeline of the app's own, with no root and no HBR ("The
audio bypass" in `docs/playback-settings.md`). It needs an eARC receiver and was tested on webOS 26
(an LG G6). When chosen, nothing is checked: on a TV or receiver that cannot take it there is no
sound, and setting the row back to Automatic restores it. With WOW Orchestra the TV mixes
everything itself: GStreamer passthrough has no sound, and LPCM via GStreamer becomes the TV's mix.

**Convert to AC-3** decodes the track in the app and encodes Dolby Digital 5.1 (640 kb/s), which
every TV plays and passes to a receiver. **Convert to E-AC-3** encodes Dolby Digital Plus 5.1 at
2 Mb/s (384 kb/s for stereo; FFmpeg's encoder stops at 5.1 and has no Atmos); Automatic uses it
under WOW Orchestra. *E-AC-3 bitrate* can lower it to 1 Mb/s in the standard frames every
decoder takes: a receiver that plays no sound with E-AC-3 should try that, then Convert to AC-3. On the TV's speakers and
under WOW Orchestra, Automatic sends an LPCM track of 2, 6 or 8 channels through LPCM via GStreamer
as it is.
**Stereo LPCM** gives the TV a mono or stereo LPCM track as its own stereo PCM (48 kHz, 16 bit);
Automatic uses it there for a mono track, and for stereo on a TV without the GStreamer routes. **Server transcode** has the Jellyfin server convert it.

**What reaches the receiver**

| Soundtrack | GStreamer passthrough (where the TV and receiver take it) | System passthrough, without HBR | System passthrough, with HBR (rooted TV, see below) |
|---|---|---|---|
| DTS | DTS | DTS 5.1 core | DTS |
| DTS-HD MA | full rate | full DTS-HD MA up to about 6 Mb/s on webOS 6 over HDMI; otherwise its DTS 5.1 core | full rate |
| DTS:X | DTS:X | its DTS-HD MA or DTS core layers, as above | DTS:X |
| Dolby TrueHD / Atmos | TrueHD and Atmos | converted to Dolby Digital on the TV | TrueHD and Atmos |

A TV that had *DTS to receiver* or *Dolby TrueHD to receiver* (or the earlier single *Lossless audio
to receiver*) on starts with those rows on System passthrough; every other row starts on
Automatic.

**HBR on rooted TVs.** With System passthrough, full-rate DTS-HD MA, DTS:X and TrueHD/Atmos need the TV's HDMI
eARC link in its 8-channel high-bitrate mode, which LG does not open to an app's playback. On a
rooted TV the `earc_route` kernel module from [dts_restore_plus](https://github.com/josippapez/dts_restore_plus) can. Native
Jelly does not install kernel modules itself: it uses HBR automatically whenever a package on the TV
provides the module's `/dev/earc_route` lease node in Native Jelly's sandbox, and behaves exactly as
without HBR when none does.

On a rooted webOS 6 TV (kernel 4.4, Homebrew Channel) there are two ways to install it, both opt-in:

- **From Native Jelly.** With a TrueHD, DTS or DTS-HD row on System passthrough, *Settings → Video & playback* shows
  *Atmos, TrueHD and DTS:X (root)*. Choose **Download and install** and confirm: Native Jelly
  downloads the module from this repository at a pinned commit, refuses it unless its SHA-256 matches
  the one built into the app, and installs it as root through the Homebrew Channel, loaded now and at
  every start of the TV. **Remove** undoes it.
- **With Native Jelly HBR**, a small companion app in [`companion/hbr/`](../companion/hbr/) that does
  the same in five guided steps.

The module runs in the TV's kernel, so use it at your own risk. dts_restore_plus's **DTS Enabler**
(2.86.9 and later) ships the same module with these HBR hooks, switched off, and leaves apps to
switch them on themselves. With it installed, Native Jelly's install uses DTS Enabler's module
instead of loading a second one: it only switches HBR on and puts the lease node in Native Jelly's
sandbox, and **Remove** puts DTS Enabler's settings back. Tested on an LG C1 (webOS 6) with a Sony STR-DN1080 and with an LG
soundbar on eARC.

How each route works, for developers: [playback-settings.md](playback-settings.md).

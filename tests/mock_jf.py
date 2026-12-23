#!/usr/bin/env python3
"""A small Jellyfin REST mock for Native Jelly (password + Quick Connect + browse + PlaybackInfo).

Synthetic item ids are 32-hex strings. Titles stay in the closed alphabet (`s` + 8 hex digits)
so committed fixtures remain scrub-free. Serve until Ctrl-C:

    python3 tests/mock_jf.py --port 8096

`--seed N` serves a generated library instead (movie, show, mixed and home video libraries), the
same for the same seed, for the simulator's focus flows (`tests/focusfp.sh`).

The seeded files are not playable. `--media DIR` adds two verification items backed by the files of
`tests/fixtures/make_fixtures.py --only mockverify`, and `--extra-media FILE` (repeatable) adds one
film per file, with any `.ass`, `.ssa`, `.srt` or `.vtt` beside it as a sidecar. Their streams are
read with ffprobe at startup and their bytes are served with ranges; each prints its `rk=`. Both
imply `--seed 1` unless one is given.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import random
import re
import struct
import subprocess
import threading
import time
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

USER_ID = "a" * 32
SERVER_ID = "b" * 32
TOKEN = "mock-jf-token"
MOVIE_ID = "c" * 32
SHOW_ID = "d" * 32
LIBRARY_ID = "e" * 32
MIXED_ID = "f" * 32
HOME_VIDEOS_ID = "9" * 32
VIDEO_ID = "8" * 32
COLLECTION_ID = "5" * 32
PERSON_ID = "7" * 32
BARE_PERSON_ID = "6" * 32


def item(iid: str, itype: str, name: str, **extra) -> dict:
    row = {
        "Id": iid,
        "Name": name,
        "Type": itype,
        "ServerId": SERVER_ID,
        "ImageTags": {"Primary": "tag1"},
        "UserData": {"PlaybackPositionTicks": 0, "PlayCount": 0, "Played": False},
        "RunTimeTicks": 5_400_000_0000,
        "ProviderIds": {},
    }
    row.update(extra)
    return row


# A biography long enough for the person page's sheet to page, in the closed alphabet.
BIOGRAPHY = "\n\n".join([" ".join(["s1a2b3c4d s5e6f7081 s9a0b1c2d"] * 40)] * 4)

# The movie's cast, and the person items behind it: one with every profile field, one with none.
# A server sends a birthday as its own midnight in UTC; this one is a server eight hours east.
CAST = [
    {"Id": PERSON_ID, "Name": "sperson01", "Role": "srole0001", "Type": "Actor",
     "PrimaryImageTag": "tag1"},
    {"Id": BARE_PERSON_ID, "Name": "sperson02", "Role": "srole0002", "Type": "Actor"},
]
PEOPLE = {
    PERSON_ID: item(PERSON_ID, "Person", "sperson01", Overview=BIOGRAPHY,
                    PremiereDate="1956-03-04T16:00:00.0000000Z",
                    EndDate="2017-06-01T16:00:00.0000000Z",
                    ProductionLocations=["splace001"]),
    BARE_PERSON_ID: item(BARE_PERSON_ID, "Person", "sperson02"),
}

CATALOG = [
    item(LIBRARY_ID, "CollectionFolder", "s11111111", CollectionType="movies"),
    item(MOVIE_ID, "Movie", "s3fa90c12", ProductionYear=2011, PremiereDate="2011-03-14", People=CAST),
    item(SHOW_ID, "Series", "s8bb12c00", ChildCount=1),
    item(VIDEO_ID, "Video", "s5d0e7a21"),
]

# The libraries /UserViews lists, and what each holds. A "Mixed Movies and Shows" library is a
# CollectionFolder with NO CollectionType (issue #35); a Home Videos one holds Video items (#38).
VIEWS = [
    CATALOG[0],
    item(MIXED_ID, "CollectionFolder", "s22222222"),
    item(HOME_VIDEOS_ID, "CollectionFolder", "s33333333", CollectionType="homevideos"),
]
CONTENTS = {
    LIBRARY_ID: [CATALOG[1]],
    MIXED_ID: [CATALOG[1], CATALOG[2], CATALOG[3]],
    HOME_VIDEOS_ID: [CATALOG[3]],
    COLLECTION_ID: [CATALOG[1], CATALOG[2]],
}
COLLECTIONS = [item(COLLECTION_ID, "BoxSet", "s44444444")]


# The user's configuration: GET /Users/Me serves it and POST /Users/Configuration replaces it
# whole, as the real server does (Settings > Audio & subtitle languages, jf/preferences.rs).
CONFIG = {
    "AudioLanguagePreference": "eng",
    "PlayDefaultAudioTrack": True,
    "SubtitleLanguagePreference": "",
    "SubtitleMode": "Default",
    "OrderedViews": [],
    "HidePlayedInLatest": True,
    "EnableNextEpisodeAutoPlay": True,
}

CULTURES = [
    {"Name": "English", "DisplayName": "English", "TwoLetterISOLanguageName": "en",
     "ThreeLetterISOLanguageName": "eng", "ThreeLetterISOLanguageNames": ["eng"]},
    {"Name": "French", "DisplayName": "French", "TwoLetterISOLanguageName": "fr",
     "ThreeLetterISOLanguageName": "fre", "ThreeLetterISOLanguageNames": ["fre", "fra"]},
    {"Name": "German", "DisplayName": "German", "TwoLetterISOLanguageName": "de",
     "ThreeLetterISOLanguageName": "ger", "ThreeLetterISOLanguageNames": ["ger", "deu"]},
    {"Name": "Japanese", "DisplayName": "Japanese", "TwoLetterISOLanguageName": "ja",
     "ThreeLetterISOLanguageName": "jpn", "ThreeLetterISOLanguageNames": ["jpn"]},
]


def json_bytes(obj) -> bytes:
    return json.dumps(obj).encode()


class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        print(f"mock_jf: {fmt % args}", flush=True)

    def _send(self, status: int, body: bytes, ctype="application/json"):
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        path = urlparse(self.path).path.rstrip("/") or "/"
        if path == "/System/Info/Public":
            return self._send(200, json_bytes({
                "Id": SERVER_ID, "ServerName": "s00000001", "Version": "10.11.0",
                "ProductName": "Jellyfin Server", "StartupWizardCompleted": True,
            }))
        if path == "/Users/Me":
            return self._send(200, json_bytes({
                "Id": USER_ID, "Name": "suser0001", "ServerId": SERVER_ID,
                "Configuration": CONFIG,
            }))
        if path == "/Localization/Cultures":
            return self._send(200, json_bytes(CULTURES))
        if path == "/UserViews":
            return self._send(200, json_bytes({"Items": VIEWS, "TotalRecordCount": len(VIEWS)}))
        if path == "/Items":
            q = parse_qs(urlparse(self.path).query)
            rows = CONTENTS.get(q.get("ParentId", [LIBRARY_ID])[0], [])
            types = q.get("IncludeItemTypes", [""])[0]
            if types:
                rows = [r for r in rows if r["Type"] in types.split(",")]
            return self._send(200, json_bytes({"Items": rows, "TotalRecordCount": len(rows)}))
        if path.startswith("/Items/") and path.endswith("/SpecialFeatures"):
            return self._send(200, json_bytes([]))
        if path == "/Items/Latest":
            return self._send(200, json_bytes([CATALOG[1]]))
        if path == "/Items/Filters2":
            return self._send(200, json_bytes({"Genres": []}))
        if path.startswith("/Items/") and path.endswith("/Collections"):
            iid = path.split("/")[2]
            rows = [c for c in COLLECTIONS if any(m["Id"] == iid for m in CONTENTS[c["Id"]])]
            return self._send(200, json_bytes({"Items": rows, "TotalRecordCount": len(rows)}))
        if path.startswith("/Items/") and "/Images/" not in path:
            iid = path.split("/")[2]
            found = PEOPLE.get(iid) or next((x for x in CATALOG + COLLECTIONS if x["Id"] == iid), CATALOG[1])
            return self._send(200, json_bytes(found))
        if path in ("/UserItems/Resume", "/Shows/NextUp"):
            return self._send(200, json_bytes({"Items": [CATALOG[1]], "TotalRecordCount": 1}))
        if path == "/QuickConnect/Enabled":
            return self._send(200, b"true")
        if path == "/QuickConnect/Connect":
            return self._send(200, json_bytes({"Authenticated": False}))
        if path.startswith("/Videos/") and "/stream" in path:
            self._send(200, b"\x00" * 16, "application/octet-stream")
            return
        self._send(404, b"{}")

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0") or 0)
        body = self.rfile.read(length) if length else b""
        path = urlparse(self.path).path.rstrip("/") or "/"
        if path == "/Users/Configuration":
            CONFIG.clear()
            CONFIG.update(json.loads(body or b"{}"))
            return self._send(204, b"")
        if path == "/Users/AuthenticateByName":
            return self._send(200, json_bytes({
                "AccessToken": TOKEN,
                "User": {"Id": USER_ID, "Name": "suser0001"},
                "SessionInfo": {"Id": "sess1"},
            }))
        if path == "/QuickConnect/Initiate":
            return self._send(200, json_bytes({"Secret": "sec", "Code": "123456"}))
        if path.endswith("/PlaybackInfo"):
            return self._send(200, json_bytes({
                "MediaSources": [{
                    "Id": MOVIE_ID,
                    "SupportsDirectPlay": True,
                    "SupportsDirectStream": True,
                    "SupportsTranscoding": True,
                    "Path": "file.mkv",
                    "Container": "mkv",
                    "MediaStreams": [],
                }],
                "PlaySessionId": "play1",
            }))
        if path.startswith("/Sessions/Playing"):
            return self._send(204, b"")
        self._send(404, b"{}")

    def do_DELETE(self):
        self._send(204, b"")


# ---------------------------------------------------------------- the seeded library ----
# `--seed` serves this instead of the fixed answers above, which stay for their own users.
# A request it cannot answer is a 404 recorded in `server.unknown`, never a made-up answer.

# An item's GUID begins with 13 hex digits of the integer key the client derives from it
# (rust-modules/src/jf/ids.rs), so the focus flows' 1001 (first movie) and 2001 (first show) hold.
SEEDED_LIBRARIES = ((1, "movies"), (2, "tvshows"), (3, None), (4, "homevideos"))
SEEDED_EPOCH = 1_690_000_000
# The film whose playback the server refuses, for the player's failure read-out (focus flow 9).
REFUSED_KEY = 1130
# The opt-in playable items' keys, the ones mock_pms.py gave them.
VERIFY_SHOW_KEY, VERIFY_SEASON_KEY, V1_KEY, V2_KEY = 900001, 900002, 900003, 900004
EXTRA_MEDIA_KEY = 990001
CONTENT_TYPES = {"mkv": "video/x-matroska", "mp4": "video/mp4"}
SIDECARS = ("ass", "ssa", "srt", "vtt")
# `VideoRangeType` of a Dolby Vision stream, by its base layer's compatibility id.
DOVI_RANGES = {0: "DOVI", 1: "DOVIWithHDR10", 2: "DOVIWithSDR", 4: "DOVIWithHLG", 6: "DOVIWithHDR10"}
TICKS_PER_SECOND = 10_000_000


def iso(seconds: int) -> str:
    return time.strftime("%Y-%m-%dT%H:%M:%S.0000000Z", time.gmtime(seconds))


def png(width: int, height: int, rgb: bytes) -> bytes:
    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    rows = (b"\x00" + rgb * width) * height
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def page(rows: list, q: dict) -> dict:
    start = int(q.get("startindex", 0))
    end = start + int(q["limit"]) if "limit" in q else None
    return {"Items": rows[start:end], "TotalRecordCount": len(rows), "StartIndex": start}


def stream_dto(stream: dict) -> dict | None:
    """One ffprobe stream as a `MediaStream`, or None for a kind the client has no use for."""
    kind = {"video": "Video", "audio": "Audio", "subtitle": "Subtitle"}.get(stream.get("codec_type"))
    if kind is None:
        return None
    tags = {k.lower(): str(v) for k, v in (stream.get("tags") or {}).items()}
    disposition = stream.get("disposition") or {}
    codec = stream.get("codec_name", "")
    lang = tags.get("language", "")
    out = {"Type": kind, "Index": int(stream.get("index", 0)), "Codec": codec,
           "IsDefault": bool(disposition.get("default")), "IsForced": bool(disposition.get("forced")),
           "IsExternal": False, "DisplayTitle": f"{lang or 'und'} ({codec.upper()})"}
    if lang:
        out["Language"] = lang
    if tags.get("title"):
        out["Title"] = tags["title"]
    if kind == "Audio":
        out.update(Channels=int(stream.get("channels", 0)), ChannelLayout=stream.get("channel_layout", ""))
    if kind == "Video":
        num, _, den = stream.get("avg_frame_rate", "0/1").partition("/")
        pix = stream.get("pix_fmt", "")
        transfer = stream.get("color_transfer", "")
        out.update(Width=int(stream.get("width", 0)), Height=int(stream.get("height", 0)),
                   RealFrameRate=float(num or 0) / max(1.0, float(den or 1)),
                   BitDepth=12 if "p12" in pix else 10 if "p10" in pix else 8,
                   VideoRangeType={"smpte2084": "HDR10", "arib-std-b67": "HLG"}.get(transfer, "SDR"))
        if transfer:
            out["ColorTransfer"] = transfer
        for data in stream.get("side_data_list") or []:
            if data.get("side_data_type") != "DOVI configuration record":
                continue
            compat = int(data.get("dv_bl_signal_compatibility_id", 0))
            out.update(VideoRangeType=DOVI_RANGES.get(compat, "DOVI"), DvBlSignalCompatibilityId=compat,
                       DvVersionMajor=int(data.get("dv_version_major", 0)),
                       DvVersionMinor=int(data.get("dv_version_minor", 0)),
                       DvProfile=int(data.get("dv_profile", 0)), DvLevel=int(data.get("dv_level", 0)),
                       RpuPresentFlag=int(data.get("rpu_present_flag", 0)),
                       ElPresentFlag=int(data.get("el_present_flag", 0)),
                       BlPresentFlag=int(data.get("bl_present_flag", 0)))
    return out


class SeededLibrary:
    def __init__(self, seed: int, media=None, extra_media=()):
        self.seed = seed
        self.rng = random.Random(seed)
        self.items: dict[str, dict] = {}  # every item by GUID; "_" keys never go on the wire
        self.clock = SEEDED_EPOCH + 20_000_000  # advances per write, so answers never read the time
        self.views = [self._add(key, "CollectionFolder", None, CollectionType=kind)
                      for key, kind in SEEDED_LIBRARIES]
        movies, shows, mixed, videos = self.views
        self.genres = [self._add(200 + n, "Genre", None) for n in range(1, 9)]
        self.tags = [self._name() for _ in range(4)]
        self.people = [self._add(100 + n, "Person", None, Overview=self._words(60),
                                 PremiereDate=iso(n * 10_000_000),
                                 ProductionLocations=[self._name()]) for n in range(1, 21)]
        films = [self._movie(1000 + n, movies) for n in range(1, 131)]
        for n in range(1, 25):
            self._show(2000 + n, shows, seasons=2, episodes=6)
        for n in range(1, 7):
            self._movie(4000 + n, mixed)
        self._show(2025, mixed, seasons=1, episodes=3)
        for n in range(1, 9):
            self._video(3000 + n, videos)
        for n in range(1, 4):
            members = films[n * 7:n * 7 + 5]
            self._add(5000 + n, "BoxSet", None, ChildCount=len(members),
                      _members=[m["Id"] for m in members])
        self._seed_watch_state()
        # After the seeded items, so that asking for none leaves every generated byte as it was.
        if media is not None:
            self._add_verification_media(pathlib.Path(media), movies, shows)
        for n, path in enumerate(extra_media):
            self._add_extra_media(EXTRA_MEDIA_KEY + n, pathlib.Path(path), movies)

    # --- playable files ----------------------------------------------------------------------

    def _probe(self, path: pathlib.Path) -> dict:
        if not path.is_file():
            raise ValueError(f"media file is missing: {path}")
        try:
            return json.loads(subprocess.check_output(
                ["ffprobe", "-v", "error", "-show_format", "-show_streams", "-of", "json", str(path)],
                stderr=subprocess.STDOUT))
        except FileNotFoundError as e:
            raise ValueError("ffprobe is required with --media/--extra-media") from e
        except (subprocess.CalledProcessError, ValueError) as e:
            raise ValueError(f"ffprobe failed for {path}: {e}") from e

    def _back(self, row: dict, path: pathlib.Path, sidecars: list) -> None:
        """Make `row` play `path`: its media source from what the file holds, plus `sidecars`."""
        container = path.suffix.lstrip(".").lower()
        if container not in CONTENT_TYPES:
            raise ValueError(f"unsupported container {container!r}: {path}")
        info = self._probe(path)
        streams = [s for s in map(stream_dto, info.get("streams", [])) if s]
        audio = next((s for s in streams if s["Type"] == "Audio"), None)
        seconds = float(info.get("format", {}).get("duration", 0))
        if audio is None or not any(s["Type"] == "Video" for s in streams) or seconds <= 0:
            raise ValueError(f"media needs a video stream, an audio stream and a duration: {path}")
        files = {}
        for sidecar in sidecars:
            codec = sidecar.suffix.lstrip(".").lower()
            index = max(s["Index"] for s in streams) + 1
            streams.append({"Type": "Subtitle", "Index": index, "Codec": "subrip" if codec == "srt" else codec,
                            "Language": "eng", "IsExternal": True, "IsTextSubtitleStream": True,
                            "SupportsExternalStream": True, "Path": sidecar.name,
                            "DisplayTitle": f"eng (external {codec.upper()})"})
            files[index] = sidecar
        size = path.stat().st_size
        ticks = int(seconds * TICKS_PER_SECOND)
        source = {"Id": row["Id"], "Name": row["Name"], "Protocol": "File", "Path": path.name,
                  "Container": container, "Size": size, "Bitrate": int(size * 8 / seconds),
                  "RunTimeTicks": ticks, "SupportsDirectPlay": True, "SupportsDirectStream": True,
                  "SupportsTranscoding": True, "DefaultAudioStreamIndex": audio["Index"],
                  "MediaStreams": streams}
        row.update(RunTimeTicks=ticks, MediaSources=[source], _file=path, _sidecars=files)

    def _add_verification_media(self, folder: pathlib.Path, movies: dict, shows: dict) -> None:
        """An episode with two audio and two subtitle tracks, and a film with a sidecar."""
        show = self._add(VERIFY_SHOW_KEY, "Series", shows, ChildCount=1, RecursiveItemCount=1)
        inherited = {"SeriesId": show["Id"], "SeriesName": show["Name"],
                     "SeriesPrimaryImageTag": show["ImageTags"]["Primary"]}
        season = self._add(VERIFY_SEASON_KEY, "Season", show, IndexNumber=1, ChildCount=1,
                           RecursiveItemCount=1, **inherited)
        episode = self._add(V1_KEY, "Episode", season, IndexNumber=1, ParentIndexNumber=1,
                            SeasonId=season["Id"], SeasonName=season["Name"], **inherited)
        self._back(episode, folder / "mockverify-v1.mkv", [])
        film = self._add(V2_KEY, "Movie", movies)
        self._back(film, folder / "mockverify-v2.mkv", [folder / "mockverify-v2.eng.srt"])
        source = film["MediaSources"][0]
        source["DefaultSubtitleStreamIndex"] = source["MediaStreams"][-1]["Index"]

    def _add_extra_media(self, key: int, path: pathlib.Path, movies: dict) -> None:
        sidecars = [s for s in (path.with_suffix("." + e) for e in SIDECARS) if s.is_file()]
        self._back(self._add(key, "Movie", movies), path, sidecars)

    def sidecar(self, row: dict, index: str, fmt: str) -> bytes | None:
        """A sidecar as the client asks for it: as the file is, or converted to SubRip."""
        path = row.get("_sidecars", {}).get(int(index)) if index.isdigit() else None
        if path is None:
            return None
        if fmt == path.suffix.lstrip(".").lower():
            return path.read_bytes()
        if fmt != "srt":
            return None
        return subprocess.check_output(["ffmpeg", "-v", "error", "-i", str(path), "-f", "srt", "-"])

    # --- generation --------------------------------------------------------------------------

    def _name(self) -> str:
        return "s%08x" % self.rng.getrandbits(32)

    def _words(self, n: int) -> str:
        return " ".join(self._name() for _ in range(n))

    def _add(self, key: int, kind: str, parent: dict | None, **extra) -> dict:
        tail = hashlib.sha256(f"{self.seed}:{key}".encode()).hexdigest()
        iid = format(key, "013x") + tail[:19]
        name = self._name()
        row = {"Id": iid, "Name": name, "SortName": name, "Type": kind, "ServerId": SERVER_ID,
               "DateCreated": iso(SEEDED_EPOCH + key * 60), "ImageTags": {"Primary": tail[20:28]},
               "UserData": {"PlaybackPositionTicks": 0, "PlayCount": 0, "Played": False,
                            "IsFavorite": False},
               "_key": key}
        if parent:
            row["ParentId"] = parent["Id"]
        row.update(extra)
        self.items[iid] = row
        return row

    def _credit(self, person: dict, kind: str) -> dict:
        role = {"Role": self._name()} if kind == "Actor" else {}
        return {"Name": person["Name"], "Id": person["Id"], "Type": kind,
                "PrimaryImageTag": person["ImageTags"]["Primary"], **role}

    def _cast(self, actors: int) -> list:
        chosen = self.rng.sample(self.people, actors + 2)
        kinds = ["Actor"] * actors + ["Director", "Writer"]
        return [self._credit(p, k) for p, k in zip(chosen, kinds)]

    def _describe(self, row: dict) -> None:
        year = 1990 + self.rng.randrange(35)
        row.update(ProductionYear=year, PremiereDate=f"{year}-03-14T00:00:00.0000000Z",
                   Overview=self._words(24), BackdropImageTags=[row["ImageTags"]["Primary"]],
                   CommunityRating=6.0 + self.rng.randrange(40) / 10, CriticRating=60 + self.rng.randrange(40))

    def _playable(self, row: dict, minutes: int) -> None:
        ticks = minutes * 60 * TICKS_PER_SECOND
        streams = [{"Type": "Video", "Index": 0, "Codec": "h264", "Width": 1920, "Height": 1080,
                    "IsDefault": True},
                   {"Type": "Audio", "Index": 1, "Codec": "ac3", "Language": "eng", "Channels": 6,
                    "IsDefault": True, "DisplayTitle": "English (AC3 5.1)"}]
        row.update(RunTimeTicks=ticks, MediaSources=[{
            "Id": row["Id"], "Name": row["Name"], "Protocol": "File", "Path": f"{row['Name']}.mkv",
            "Container": "mkv", "Size": 1_000_000_000, "Bitrate": 8_000_000, "RunTimeTicks": ticks,
            "SupportsDirectPlay": True, "SupportsDirectStream": True, "SupportsTranscoding": True,
            "DefaultAudioStreamIndex": 1, "MediaStreams": streams}])

    def _movie(self, key: int, library: dict) -> dict:
        row = self._add(key, "Movie", library)
        self._describe(row)
        minutes = 80 + self.rng.randrange(80)
        self._playable(row, minutes)
        step = minutes * 10 * TICKS_PER_SECOND
        row.update(OfficialRating="PG-13", Taglines=[self._words(4)], Studios=[{"Name": self._name()}],
                   Genres=[g["Name"] for g in self.rng.sample(self.genres, 2)],
                   Tags=[self.rng.choice(self.tags)], People=self._cast(5),
                   Chapters=[{"StartPositionTicks": i * step, "Name": self._name()} for i in range(6)])
        return row

    def _video(self, key: int, library: dict) -> None:
        row = self._add(key, "Video", library)
        row.update(Overview=self._words(12), ProductionYear=2020)
        self._playable(row, 3 + self.rng.randrange(20))

    def _show(self, key: int, library: dict, seasons: int, episodes: int) -> None:
        show = self._add(key, "Series", library)
        self._describe(show)
        show.update(OfficialRating="TV-14", Studios=[{"Name": self._name()}], Status="Continuing",
                    Genres=[g["Name"] for g in self.rng.sample(self.genres, 2)],
                    Tags=[self.rng.choice(self.tags)], People=self._cast(6),
                    ChildCount=seasons, RecursiveItemCount=seasons * episodes)
        inherited = {"SeriesId": show["Id"], "SeriesName": show["Name"],
                     "SeriesPrimaryImageTag": show["ImageTags"]["Primary"],
                     "ParentBackdropItemId": show["Id"], "ParentBackdropImageTags": show["BackdropImageTags"]}
        for s in range(1, seasons + 1):
            season = self._add(key * 10 + s, "Season", show, IndexNumber=s, ChildCount=episodes,
                               RecursiveItemCount=episodes, **inherited)
            for e in range(1, episodes + 1):
                row = self._add(season["_key"] * 10 + e, "Episode", season, IndexNumber=e,
                                ParentIndexNumber=s, SeasonId=season["Id"], SeasonName=season["Name"],
                                Overview=self._words(20), People=self._cast(3),
                                PremiereDate=f"{show['ProductionYear']}-{s:02d}-{e:02d}T00:00:00.0000000Z",
                                ProductionYear=show["ProductionYear"], **inherited)
                self._playable(row, 40 + self.rng.randrange(20))

    def _seed_watch_state(self) -> None:
        playable = sorted((r for r in self.items.values() if "MediaSources" in r), key=lambda r: r["_key"])
        for i, row in enumerate(playable):
            data = row["UserData"]
            if i % 3 == 0:
                data.update(Played=True, PlayCount=1, LastPlayedDate=iso(SEEDED_EPOCH + 10_000_000 + i))
            elif i % 6 == 1:
                data.update(PlaybackPositionTicks=row["RunTimeTicks"] // 3,
                            LastPlayedDate=iso(SEEDED_EPOCH + 10_100_000 + i))
        for key in (1002, 1012, 2002, 200111, 101):
            next(r for r in self.items.values() if r["_key"] == key)["UserData"]["IsFavorite"] = True

    # --- reading -----------------------------------------------------------------------------

    def of(self, *kinds: str) -> list:
        return sorted((r for r in self.items.values() if r["Type"] in kinds), key=lambda r: r["_key"])

    def within(self, row: dict, ancestor: str) -> bool:
        while row := self.items.get(row.get("ParentId", "")):
            if row["Id"] == ancestor:
                return True
        return False

    def leaves(self, folder: dict) -> list:
        return [r for r in self.of("Episode") if self.within(r, folder["Id"])]

    def user_data(self, row: dict) -> dict:
        if row["Type"] not in ("Series", "Season"):
            return dict(row["UserData"])
        unplayed = sum(not e["UserData"]["Played"] for e in self.leaves(row))
        return {**row["UserData"], "UnplayedItemCount": unplayed, "Played": unplayed == 0}

    def dto(self, row: dict, fields: str | None = None) -> dict:
        """The wire item. A list (`fields` given) carries the heavy members only when asked."""
        out = {k: v for k, v in row.items() if not k.startswith("_")}
        out["UserData"] = self.user_data(row)
        if fields is not None:
            asked = fields.split(",")
            for heavy in ("People", "MediaSources", "Chapters"):
                if heavy not in asked:
                    out.pop(heavy, None)
        return out

    def listing(self, rows: list, q: dict) -> dict:
        out = page(rows, q)
        out["Items"] = [self.dto(r, q.get("fields", "")) for r in out["Items"]]
        return out

    def items_query(self, q: dict) -> list:
        parent = self.items.get(q.get("parentid", ""))
        types = [t for t in q.get("includeitemtypes", "").split(",") if t]
        if "ids" in q:
            rows = [self.items[i] for i in q["ids"].split(",") if i in self.items]
        elif parent and parent["Type"] == "BoxSet":
            rows = [self.items[i] for i in parent["_members"]]
        else:
            rows = self.of(*(types or ("Movie", "Series", "Season", "Episode", "Video", "BoxSet")))
            if "parentid" in q:
                recursive = q.get("recursive") == "true"
                rows = [r for r in rows if (self.within(r, q["parentid"]) if recursive
                                            else r.get("ParentId") == q["parentid"])]
        if types:
            rows = [r for r in rows if r["Type"] in types]
        if "personids" in q:
            rows = [r for r in rows if any(p["Id"] == q["personids"] for p in r.get("People", []))]
        # The values of one parameter are alternatives; each parameter narrows the others.
        if "genreids" in q:
            names = {self.items[i]["Name"] for i in q["genreids"].split(",") if i in self.items}
            rows = [r for r in rows if names & set(r.get("Genres", []))]
        for param, field in (("genres", "Genres"), ("tags", "Tags")):
            if param in q:
                rows = [r for r in rows if set(q[param].split("|")) & set(r.get(field, []))]
        if "namestartswith" in q:
            rows = [r for r in rows if r["SortName"].lower().startswith(q["namestartswith"].lower())]
        if "namelessthan" in q:
            rows = [r for r in rows if r["SortName"].lower() < q["namelessthan"].lower()]
        if q.keys() & {"anyprovideridequals", "hasimdbid", "hastmdbid", "hastvdbid"}:
            raise ValueError("provider ids")  # no seeded item has one
        if "searchterm" in q:
            term = q["searchterm"].lower()
            rows = [r for r in rows if term in r["Name"].lower()]
        if q.get("filters") == "IsUnplayed":
            rows = [r for r in rows if not self.user_data(r)["Played"]]
        elif q.get("filters") == "IsFavorite":
            rows = [r for r in rows if r["UserData"]["IsFavorite"]]
        elif "filters" in q:
            raise ValueError("filters")
        if "sortby" in q:
            rows = self.sort(rows, q["sortby"].split(","), q.get("sortorder") == "Descending")
        return rows

    def sort(self, rows: list, fields: list, descending: bool) -> list:
        if fields[0] == "Random":
            return sorted(rows, key=lambda r: hashlib.sha256(r["Id"].encode()).digest())
        values = {
            "SortName": lambda r: r["SortName"], "DateCreated": lambda r: r["DateCreated"],
            "PremiereDate": lambda r: r.get("PremiereDate", ""),
            "ProductionYear": lambda r: r.get("ProductionYear", 0),
            "CommunityRating": lambda r: r.get("CommunityRating", 0),
            "CriticRating": lambda r: r.get("CriticRating", 0),
            "DatePlayed": lambda r: r["UserData"].get("LastPlayedDate", ""),
            "PlayCount": lambda r: r["UserData"]["PlayCount"],
            "Runtime": lambda r: r.get("RunTimeTicks", 0),
            "SeriesSortName": lambda r: r.get("SeriesName", ""),
            "ParentIndexNumber": lambda r: r.get("ParentIndexNumber", 0),
            "IndexNumber": lambda r: r.get("IndexNumber", 0),
        }
        if not set(fields) <= values.keys():
            raise ValueError("sortby")
        return sorted(rows, key=lambda r: [values[f](r) for f in fields], reverse=descending)

    def resume(self, q: dict) -> list:
        rows = [r for r in self.of("Movie", "Episode", "Video")
                if r["UserData"]["PlaybackPositionTicks"] > 0
                and ("parentid" not in q or self.within(r, q["parentid"]))]
        return self.sort(rows, ["DatePlayed"], True)

    def next_up(self, q: dict) -> list:
        found = []
        for show in self.of("Series"):
            if q.get("seriesid", show["Id"]) != show["Id"]:
                continue
            if "parentid" in q and not self.within(show, q["parentid"]):
                continue
            episodes = self.leaves(show)
            seen = [i for i, e in enumerate(episodes) if e["UserData"]["Played"]]
            if not seen and "seriesid" not in q:
                continue
            after = episodes[seen[-1] + 1 if seen else 0:]
            if not after:
                continue
            if q.get("enableresumable") == "false" and after[0]["UserData"]["PlaybackPositionTicks"]:
                continue
            last = max((e["UserData"].get("LastPlayedDate", "") for e in episodes), default="")
            found.append((last, after[0]))
        return [row for _, row in sorted(found, key=lambda pair: pair[0], reverse=True)]

    def get(self, path: str, q: dict):
        """A JSON-able answer, or None for a request this library does not know."""
        parts = path.strip("/").split("/")
        fields = q.get("fields", "")
        if path == "/UserViews":
            return self.listing(self.views, {})
        if path == "/Items":
            return self.listing(self.items_query(q), q)
        if path == "/Items/Latest":
            # Newest first; the client groups a show library by series.
            rows = [r for r in self.of("Movie", "Series", "Video") if self.within(r, q.get("parentid", ""))]
            if CONFIG.get("HidePlayedInLatest"):
                rows = [r for r in rows if not self.user_data(r)["Played"]]
            return [self.dto(r, fields) for r in rows[::-1][:int(q.get("limit", 20))]]
        if path in ("/Items/Filters", "/Items/Filters2"):
            rows = self.items_query({**q, "recursive": "true"})
            genres = [g for g in self.genres if any(g["Name"] in r.get("Genres", []) for r in rows)]
            tags = sorted({t for r in rows for t in r.get("Tags", [])})
            if path.endswith("2"):
                return {"Genres": [{"Name": g["Name"], "Id": g["Id"]} for g in genres], "Tags": []}
            return {"Genres": [g["Name"] for g in genres], "Tags": tags}
        if path == "/UserItems/Resume":
            return self.listing(self.resume(q), q)
        if path == "/Shows/NextUp":
            return self.listing(self.next_up(q), q)
        if path == "/Persons":
            term = q.get("searchterm", "").lower()
            favourite = q.get("isfavorite") == "true"
            return self.listing([p for p in self.people if term in p["Name"].lower()
                                 and (p["UserData"]["IsFavorite"] or not favourite)], q)
        # No channels and no extra subtitle fonts: what a server without them answers.
        if path in ("/LiveTv/Channels", "/LiveTv/Programs"):
            return {"Items": [], "TotalRecordCount": 0}
        if path == "/FallbackFont/Fonts":
            return []
        if path == "/Users/Public":
            return [{"Id": USER_ID, "Name": "suser0001", "ServerId": SERVER_ID, "HasPassword": True}]
        if len(parts) == 2 and parts[0] == "Items" and parts[1] in self.items:
            return self.dto(self.items[parts[1]])
        if len(parts) == 2 and parts[0] == "MediaSegments" and parts[1] in self.items:
            return self.segments(self.items[parts[1]])
        row = self.items.get(parts[1]) if len(parts) > 2 else None
        if row is None:
            return None
        if parts[0] == "Items" and len(parts) == 3:
            if parts[2] in ("SpecialFeatures", "LocalTrailers"):
                return []
            if parts[2] == "Intros":
                return {"Items": [], "TotalRecordCount": 0}
            if parts[2] == "Collections":
                return self.listing([b for b in self.of("BoxSet") if row["Id"] in b["_members"]], q)
            if parts[2] == "Similar":
                shared = set(row.get("Genres", []))
                return self.listing([r for r in self.of(row["Type"])
                                     if r["Id"] != row["Id"] and shared & set(r.get("Genres", []))], q)
        if parts[0] == "Items" and len(parts) == 5 and parts[2:4] == ["RemoteSearch", "Subtitles"]:
            return []
        if parts[0] == "Shows" and len(parts) == 3 and parts[2] == "Seasons":
            return self.listing([r for r in self.of("Season") if r["SeriesId"] == row["Id"]], q)
        if parts[0] == "Shows" and len(parts) == 3 and parts[2] == "Episodes":
            rows = [r for r in self.leaves(row) if q.get("seasonid", r["SeasonId"]) == r["SeasonId"]]
            if "adjacentto" in q:
                at = [r["Id"] for r in rows].index(q["adjacentto"])
                rows = rows[max(at - 1, 0):at + 2]
            if "sortby" in q:
                rows = self.sort(rows, q["sortby"].split(","), q.get("sortorder") == "Descending")
            return self.listing(rows, q)
        return None

    def segments(self, row: dict) -> dict:
        ticks = row.get("RunTimeTicks", 0)
        spans = []
        if row["Type"] == "Episode":
            spans.append(("Intro", 30 * TICKS_PER_SECOND, 90 * TICKS_PER_SECOND))
        if row["Type"] in ("Movie", "Episode"):
            spans.append(("Outro", ticks - 60 * TICKS_PER_SECOND, ticks))
        return {"Items": [{"ItemId": row["Id"], "Type": k, "StartTicks": a, "EndTicks": b}
                          for k, a, b in spans], "TotalRecordCount": len(spans)}

    def image(self, row: dict, kind: str, q: dict) -> bytes | None:
        if kind not in ("Primary", "Backdrop", "Thumb"):
            return None
        wide = kind != "Primary" or row["Type"] in ("Episode", "Video")
        aw, ah = (16, 9) if wide else (2, 3)
        unit = min(min(int(q.get("maxwidth", 400)), 1920) // aw, min(int(q.get("maxheight", 600)), 1080) // ah)
        rgb = hashlib.sha256(f"{row['Id']}:{kind}".encode()).digest()[:3]
        return png(max(unit, 1) * aw, max(unit, 1) * ah, rgb)

    # --- writing -----------------------------------------------------------------------------

    def now(self) -> str:
        self.clock += 1
        return iso(self.clock)

    def mark(self, row: dict, member: str, on: bool) -> dict:
        if member == "UserFavoriteItems":
            row["UserData"]["IsFavorite"] = on
        else:
            for target in [row, *(self.leaves(row) if row["Type"] in ("Series", "Season") else [])]:
                target["UserData"].update(Played=on, PlayCount=int(on), PlaybackPositionTicks=0)
                if on:
                    target["UserData"]["LastPlayedDate"] = self.now()
                else:
                    target["UserData"].pop("LastPlayedDate", None)
        return self.user_data(row)

    def report(self, path: str, body: dict) -> None:
        if not isinstance(body, dict) or body.get("ItemId") not in self.items:
            raise ValueError("ItemId")
        row = self.items[body["ItemId"]]
        if path == "/Sessions/Playing" or body.get("Failed"):
            return
        position = body.get("PositionTicks", 0)
        runtime = row.get("RunTimeTicks", 0)
        if path.endswith("/Stopped") and position >= runtime * 9 // 10:
            self.mark(row, "UserPlayedItems", True)
        else:
            if position < runtime // 20:  # the server's default minimum for a resume point
                position = 0
            row["UserData"].update(PlaybackPositionTicks=position, LastPlayedDate=self.now())


class SeededHandler(Handler):
    """`Handler`'s server-level answers, with every catalog request answered from the library."""

    FIXED_GET = ("/System/Info/Public", "/Users/Me", "/Localization/Cultures",
                 "/QuickConnect/Enabled", "/QuickConnect/Connect")
    FIXED_POST = ("/Users/Configuration", "/Users/AuthenticateByName", "/QuickConnect/Initiate")

    def _request(self):
        url = urlparse(self.path)
        return url.path.rstrip("/") or "/", {k.lower(): v[0] for k, v in parse_qs(url.query).items()}

    def _json(self, answer):
        self._send(200, json_bytes(answer))

    def _unknown(self):
        entry = f"{self.command} {self.path}"
        self.server.unknown.append(entry)
        print(f"mock_jf: UNKNOWN {entry}", flush=True)
        self._send(404, b"{}")

    def do_GET(self):
        path, q = self._request()
        if path in self.FIXED_GET:
            return super().do_GET()
        library = self.server.library
        parts = path.strip("/").split("/")
        row = library.items.get(parts[1]) if len(parts) > 1 else None
        if row and len(parts) == 4 and parts[0] == "Items" and parts[2] == "Images":
            try:
                picture = library.image(row, parts[3], q)
            except ValueError:
                return self._unknown()
            # An item without that artwork is a real 404, not a gap in the mock.
            return self._send(200, picture, "image/png") if picture else self._send(404, b"{}")
        if row and len(parts) == 3 and parts[0] == "Videos" and parts[2].startswith("stream."):
            if "_file" in row:
                return self._send_file(row["_file"])
            return super().do_GET()
        if (row and len(parts) == 7 and parts[0] == "Videos" and parts[3] == "Subtitles"
                and parts[6].startswith("Stream.")):
            text = library.sidecar(row, parts[4], parts[6].partition(".")[2])
            return self._send(200, text, "text/plain") if text is not None else self._unknown()
        # A parameter value it cannot answer is as unknown as a path.
        try:
            if path == "/Playback/BitrateTest":
                return self._send(200, bytes(min(int(q.get("size", 0)), 10_000_000)), "application/octet-stream")
            with self.server.lock:
                answer = library.get(path, q)
        except ValueError:
            return self._unknown()
        return self._unknown() if answer is None else self._json(answer)

    def do_HEAD(self):
        parts = self._request()[0].strip("/").split("/")
        row = self.server.library.items.get(parts[1]) if len(parts) == 3 and parts[0] == "Videos" else None
        if row and "_file" in row:
            return self._send_file(row["_file"])
        return self._unknown()

    def _send_file(self, path: pathlib.Path):
        """`path`'s bytes, or the one range of them that was asked for."""
        size = path.stat().st_size
        start, end, status = 0, size - 1, 200
        asked = self.headers.get("Range")
        if asked:
            match = re.fullmatch(r"bytes=(\d*)-(\d*)", asked.strip())
            first, last = match.groups() if match else ("", "")
            if first:
                start, end = int(first), min(int(last) if last else end, end)
            elif last:
                start = max(0, size - int(last))
            if not (first or last) or start >= size or end < start:
                self.send_response(416)
                self.send_header("Content-Range", f"bytes */{size}")
                self.send_header("Content-Length", "0")
                return self.end_headers()
            status = 206
        self.send_response(status)
        self.send_header("Content-Type", CONTENT_TYPES[path.suffix.lstrip(".").lower()])
        self.send_header("Content-Length", str(end - start + 1))
        self.send_header("Accept-Ranges", "bytes")
        if status == 206:
            self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
        self.end_headers()
        if self.command == "HEAD":
            return
        with path.open("rb") as source:
            source.seek(start)
            left = end - start + 1
            try:
                while left and (block := source.read(min(left, 256 * 1024))):
                    self.wfile.write(block)
                    left -= len(block)
            except (BrokenPipeError, ConnectionResetError):
                pass  # a player that seeks drops the range it no longer wants

    def do_POST(self):
        path, _ = self._request()
        if path in self.FIXED_POST:
            return super().do_POST()
        length = int(self.headers.get("Content-Length", "0") or 0)
        try:
            body = json.loads(self.rfile.read(length) or b"{}") if length else {}
        except ValueError:
            return self._unknown()
        library = self.server.library
        parts = path.strip("/").split("/")
        row = library.items.get(parts[1]) if len(parts) > 1 else None
        if path == "/Users/AuthenticateWithQuickConnect":
            return self._json({"AccessToken": TOKEN, "ServerId": SERVER_ID,
                               "User": {"Id": USER_ID, "Name": "suser0001"}})
        if path in ("/Sessions/Logout", "/LiveStreams/Close"):
            return self._send(204, b"")
        if path in ("/Sessions/Playing", "/Sessions/Playing/Progress", "/Sessions/Playing/Stopped"):
            try:
                with self.server.lock:
                    library.report(path, body)
            except ValueError:
                return self._unknown()
            return self._send(204, b"")
        if row and len(parts) == 3 and parts[0] == "Items" and parts[2] == "PlaybackInfo":
            if row["_key"] == REFUSED_KEY:
                return self._json({"MediaSources": [], "ErrorCode": "NoCompatibleStream"})
            return self._json({"MediaSources": row.get("MediaSources", []), "PlaySessionId": "play1"})
        return self._mark(True)

    def do_DELETE(self):
        if self._request()[0] == "/Videos/ActiveEncodings":
            return self._send(204, b"")
        return self._mark(False)

    def _mark(self, on: bool):
        parts = self._request()[0].strip("/").split("/")
        row = self.server.library.items.get(parts[-1])
        if not row or len(parts) != 2 or parts[0] not in ("UserPlayedItems", "UserFavoriteItems"):
            return self._unknown()
        with self.server.lock:
            answer = self.server.library.mark(row, parts[0], on)
        return self._json(answer)


def make_server(host: str, port: int, seed: int | None = None, media=None,
                extra_media=()) -> ThreadingHTTPServer:
    if seed is None and (media is not None or extra_media):
        seed = 1
    if seed is None:
        return ThreadingHTTPServer((host, port), Handler)
    httpd = ThreadingHTTPServer((host, port), SeededHandler)
    httpd.library = SeededLibrary(seed, media, extra_media)
    httpd.lock, httpd.unknown = threading.Lock(), []
    return httpd


def serve(host: str, port: int, seed: int | None = None, media=None, extra_media=()):
    httpd = make_server(host, port, seed, media, extra_media)
    for row in getattr(httpd, "library", None) and httpd.library.items.values() or ():
        if "_file" in row:
            print(f"mock_jf: media rk={row['_key']} file={row['_file']}", flush=True)
    print(f"mock_jf: serving on http://{host}:{httpd.server_address[1]}", flush=True)
    httpd.serve_forever()


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--host", default="127.0.0.1")
    p.add_argument("--port", type=int, default=8096)
    p.add_argument("--seed", type=int)
    p.add_argument("--media", metavar="DIR")
    p.add_argument("--extra-media", metavar="FILE", action="append", default=[])
    args = p.parse_args()
    serve(args.host, args.port, args.seed, args.media, args.extra_media)


if __name__ == "__main__":
    main()

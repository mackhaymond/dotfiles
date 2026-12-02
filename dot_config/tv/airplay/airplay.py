#!/usr/bin/env python3
"""airplay.py — the AirPlay half of `tv`. Runs with ~/.local/share/tv/airplay-venv/bin/python
(pyatv lives there); `tv` itself stays stdlib-only and shells out to this.

  airplay.py [--dir D] scan [--timeout S]
      Every AirPlay receiver answering mDNS _airplay._tcp within S s, as a JSON list on
      stdout: {"deviceid", "key", "name", "host", "port", "model", "manufacturer",
      "integrator", "features", "video_v1", "video_v2", "needs_pairing"}. `tv` keeps the TVs
      (drops Macs, iPhones, speakers and receivers without video).
  airplay.py [--dir D] pair-start HOST KEY [--name N]
      Pairing, run detached by `tv pair`: begin() (the TV shows a PIN), then wait up to
      120 s for the PIN in D/KEY.pin, finish(), store the credentials in D/KEY.cred (0600).
      Progress in D/KEY.pair.json: {"pid", "key", "started", "state": "starting" | "waiting"
      | "paired" | "failed" | "expired", "code"?, "error"?}. begin and finish must happen
      in one process: the PIN belongs to the live pairing session.
  airplay.py [--dir D] cast HOST KEY URL [--tv ID] [--serial S] [--stop-file F] [--tv-cmd JSON]
      The cast daemon, spawned detached by `tv b`: hands URL to the receiver and holds the
      session (closing the connection stops playback). State in D/KEY.cast.json:
      {"pid", "tv", "key", "host", "started", "state": "starting" | "playing" | "paused" |
      "ended" | "failed", "error"?, "code"?, "fallback"?}. Keeps the Mac from idle-sleeping
      while alive (caffeinate -i -w <pid>).

KEY is the receiver's deviceid, lowercase hex without colons (10:21:23:9B:80:55 ->
1021239b8055). Every command first finds the receiver at HOST by unicast mDNS and checks
that it still is KEY (else a multicast scan for KEY): credentials only go to that device.

Cast daemon control (signals to its pid, which is in cast.json):
  SIGTERM  stop: close the connection (the TV leaves AirPlay), state "ended", no fallback.
  SIGHUP   disarm the Roku app fallback (a handoff is switching the TV to the app); keep
           holding the session until it ends or SIGTERM.
  SIGUSR1  pause (setRate 0)      SIGUSR2  play (setRate 1)
How a session ends:
  receiver side, never a fallback: it reports playbackState stopped/ended/failed/...,
    closes the event channel or connection cleanly, or (a Roku) ECP shows an app other
    than AirPlay (586995) on two polls 30 s apart — the user left AirPlay, or the TV
    went off. State "ended".
  sender/network side: 3 failed /feedback calls in a row (an error or a non-2xx answer),
    or the connection reset/timed out. State "failed". On a Roku (--serial), after it was
    playing, armed, no `tv off` since it started (--stop-file newer than the start), the
    Mac didn't sleep meanwhile (wall clock ran >30 s ahead of the monotonic clock since
    the last good feedback), and the Roku is on and showing home or AirPlay: the daemon
    starts the Roku app instead: <tv-cmd> --tv <serial> b --via app --fallback.
Credentials the receiver rejects (its pairing was reset) or that don't parse: code
"pair_required", and D/KEY.cred is moved aside to D/KEY.cred.rejected (so `tv` shows the
TV as needing a PIN again). Errors never include the credentials.

Logging: playbackState changes, warnings and errors at INFO+; receiver notifications
(~1/s) at DEBUG (not logged). The log is capped at ~1 MB per cast (tv truncates it at
each start).

How a URL is cast:
  video v2 (features bit 49; Roku, LG, Samsung — they 404 pyatv's /play): the queue flow
    macOS uses for third-party receivers (after castor's video2.go): pair-verify + session
    SETUP with NTP timing + event channel, /feedback every 2 s, RECORD, SETUP a
    remote-control stream (type 130), then POST /command insertPlayQueueItem,
    setProperty actionAtItemEnd 1, setRate 1.0 — all must answer 200.
  video v1 (bit 0, not bit 49): pyatv's own /play, with the receiver's refusals of the
    optional /setProperty and /rate calls ignored.
"""
import argparse
import asyncio
import json
import logging
import os
from pathlib import Path
import plistlib
import signal
import socket
import subprocess
import sys
import time
import urllib.request
import uuid
import xml.etree.ElementTree as ET

import pyatv
from pyatv import exceptions
from pyatv.auth.hap_pairing import parse_credentials
from pyatv.const import PairingRequirement, Protocol
from pyatv.protocols.airplay import channels
from pyatv.protocols.airplay.player import timing_server
from pyatv.protocols.airplay.utils import AirPlayMajorVersion, get_protocol_version
from pyatv.protocols.raop.protocols import StreamContext, airplayv1, airplayv2
from pyatv.settings import AirPlayVersion
from pyatv.support import rtsp
from pyatv.support.http import decode_bplist_from_body, http_connect

DEFAULT_DIR = Path(os.environ.get("TV_AIRPLAY_DIR") or Path.home() / ".local/state/tv/airplay")
VIDEO_V1 = 1 << 0
VIDEO_V2 = 1 << 49
CLIENT_TYPE_UUID = "A6B27562-B43A-4F2D-B75F-82391E250194"
LOCATE_TIMEOUT = 3
PAIR_WAIT = 120
FEEDBACK_INTERVAL = 2.0
FEEDBACK_FAILURES = 3
SETTLE = 3.0  # No error for this long after the queue commands: "playing".
ROKU_POLL = float(os.environ.get("TV_AIRPLAY_ROKU_POLL") or 30)  # s between ECP checks of a Roku
ROKU_MISSES = 2  # ECP polls in a row not showing AirPlay: the user left it.
SLEPT = 30.0  # Wall clock ran this far ahead of the monotonic one: the Mac slept.
FALLBACK_WAIT = float(os.environ.get("TV_AIRPLAY_FALLBACK_WAIT") or 90)  # s to wait for the Roku to answer
LOG_LIMIT = 1_000_000  # bytes of log per cast
# playbackState names that mean the item is still on: these never end the session.
PLAYBACK_ONGOING = ("loading", "buffering", "waiting", "stalled", "seeking", "readytoplay", "playing", "paused")
ROKU_PORT = 8060
AIRPLAY_PLUGIN = "586995"  # A Roku's AirPlay player (ECP media-player plugin id).
BLOOMBERG = "54000"
CAFFEINATE = os.environ.get("TV_CAFFEINATE", "/usr/bin/caffeinate")

log = logging.getLogger("airplay")


# ---------------------------------------------------------------- pyatv patches

# Third-party receivers (Roku) refuse the optional /setProperty and /rate calls pyatv's
# /play flow makes afterwards (501); that isn't a failure of the cast.
_exchange = rtsp.RtspSession.exchange


async def _lenient_exchange(self, method, uri=None, *args, **kwargs):
    try:
        return await _exchange(self, method, uri, *args, **kwargs)
    except exceptions.HttpError as error:
        if uri and uri.startswith(("/setProperty", "/rate")):
            log.warning("receiver refused %s %s: %s (ignored)", method, uri, error)
            return None
        raise


rtsp.RtspSession.exchange = _lenient_exchange

# The receiver reports playback on the event channel (POST /command from its side). pyatv
# answers them 200 and drops them; these hooks let the running cast see them, and see the
# channel close.
CAST = None  # The Cast this process runs, if any.
_parse_event = channels.EventChannel.parse_request
_event_lost = channels.EventChannel.connection_lost


def _parse_and_observe(data):
    request, raw, rest = _parse_event(data)
    if request is not None and CAST is not None:
        CAST.on_event(request)
    return request, raw, rest


def _event_channel_lost(self, exc):
    _event_lost(self, exc)
    if CAST is not None:  # A clean close is the receiver's doing; an error, the network's.
        CAST.lose(f"event channel closed ({exc or 'by the receiver'})", "sender" if exc else "receiver")


channels.EventChannel.parse_request = staticmethod(_parse_and_observe)
channels.EventChannel.connection_lost = _event_channel_lost


# ---------------------------------------------------------------- helpers

class CastError(Exception):
    def __init__(self, message, code):
        super().__init__(message)
        self.code = code


def parse_features(text):
    """The features TXT value as one int. "0x5A7FFFF7,0x1E" is lo,hi 32-bit words (often
    unpadded: "0x7F8AD0,0x38BCF46"); a single number is the whole value. 0 if unreadable."""
    words = []
    for part in str(text or "").split(","):
        part = part.strip()
        if not part:
            continue
        try:
            words.append(int(part, 16) if part.lower().startswith("0x") else int(part))
        except ValueError:
            return 0
    if not words:
        return 0
    return ((words[1] if len(words) > 1 else 0) << 32) | words[0]


def key_of(deviceid):
    """10:21:23:9B:80:55 -> 1021239b8055 (file names, `tv` ids)."""
    return "".join(c for c in str(deviceid or "").lower() if c in "0123456789abcdef")


def needs_pairing(service):
    """True unless the receiver lets us cast without a PIN: only an Apple TV that pyatv
    says needs no pairing does; third-party receivers (Roku, LG, Samsung) always want one."""
    properties = service.properties
    if getattr(service, "requires_password", False):
        return True
    if getattr(service, "pairing", None) == PairingRequirement.Mandatory:
        return True
    return not (properties.get("model") or "").startswith("AppleTV")


def target_info(conf):
    """The scan entry of a pyatv config (None without an AirPlay service or deviceid)."""
    service = conf.get_service(Protocol.AirPlay)
    if service is None:
        return None
    properties = service.properties
    deviceid = properties.get("deviceid")
    if not deviceid:
        return None
    features = parse_features(properties.get("features") or properties.get("ft"))
    return {"deviceid": deviceid.upper(), "key": key_of(deviceid), "name": conf.name, "host": str(conf.address),
            "port": service.port, "model": properties.get("model"),
            "manufacturer": properties.get("manufacturer"), "integrator": properties.get("integrator"),
            "features": hex(features),
            "video_v1": bool(features & VIDEO_V1), "video_v2": bool(features & VIDEO_V2),
            "needs_pairing": needs_pairing(service)}


def private_dir(path):
    path.mkdir(parents=True, exist_ok=True)
    os.chmod(path, 0o700)
    return path


def write_private(path, text):
    """Write text to path atomically, 0600 from the start."""
    temporary = path.with_name(f".{path.name}.{uuid.uuid4().hex}.tmp")
    fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    try:
        with os.fdopen(fd, "w") as output:
            output.write(text)
        os.replace(temporary, path)
    finally:
        try:
            os.unlink(temporary)
        except FileNotFoundError:
            pass


def write_json(path, data):
    write_private(path, json.dumps(data, ensure_ascii=False) + "\n")


async def locate(host, key, timeout=LOCATE_TIMEOUT):
    """(pyatv config, scan entry) of receiver KEY: asked at HOST first (unicast), else found
    by a multicast scan (it may have a new address). (None, None) if it doesn't answer."""
    loop = asyncio.get_running_loop()
    for hosts in ([host], None) if host else (None,):
        confs = await pyatv.scan(loop, timeout=timeout, protocol=Protocol.AirPlay, hosts=hosts)
        for conf in confs:
            info = target_info(conf)
            if info and info["key"] == key:
                return conf, info
    return None, None


def short(value, limit=400):
    """A loggable one-line rendering of a decoded receiver event."""
    text = json.dumps(value, default=lambda v: f"<{len(v)} bytes>" if isinstance(v, (bytes, bytearray)) else repr(v),
                      ensure_ascii=False)
    return text if len(text) <= limit else text[:limit] + "…"


def decode_event(body):
    """A receiver event's body as Python data: a binary plist, whose params.data is itself
    a binary plist (decoded in place). None when it isn't a plist."""
    if isinstance(body, str):
        body = body.encode("latin-1", "replace")
    if not body or not bytes(body).startswith(b"bplist"):
        return None
    data = plistlib.loads(bytes(body))
    params = data.get("params") if isinstance(data, dict) else None
    if isinstance(params, dict) and isinstance(params.get("data"), (bytes, bytearray)):
        try:
            params = dict(params, data=plistlib.loads(bytes(params["data"])))
            data = dict(data, params=params)
        except Exception:  # Not a plist inside: keep the bytes.
            pass
    return data


def event_kind(data):
    """(type, name) of a decoded receiver event. Seen on a Roku: {"params": {"data":
    {"type": "playbackState", "name": "loading" | "playing" | "paused", ...}}} and
    {"type": "notification", "name": "loadedTimeRangesChanged" | ...}; the type/name pair
    may also be at the top level. (None, None) when it has neither."""
    inner = data
    if isinstance(data, dict) and isinstance(data.get("params"), dict) and isinstance(data["params"].get("data"), dict):
        inner = data["params"]["data"]
    if not isinstance(inner, dict) or not isinstance(inner.get("type"), str):
        return None, None
    name = inner.get("name")
    return inner["type"], name if isinstance(name, str) else None


def playback_verdict(name):
    """What a playbackState name means: "playing" / "paused" (state changes), None (still
    on: loading, buffering...), "over" (stopped, ended, idle, failed, anything else)."""
    low = (name or "").lower()
    if low in ("playing", "paused"):
        return low
    if low in PLAYBACK_ONGOING:
        return None
    return "over"


def command_body(command):
    """POST /command body: bplist {"params": {"data": bplist(command)}}."""
    return plistlib.dumps({"params": {"data": plistlib.dumps(command, fmt=plistlib.FMT_BINARY)}},
                          fmt=plistlib.FMT_BINARY)


def roku_now(host, timeout=2.0):
    """(power-mode, active app id) of the Roku at host over ECP; Nones where unreadable.
    Active app None means the home screen."""
    def query(path):
        try:
            with urllib.request.urlopen(f"http://{host}:{ROKU_PORT}/{path}", timeout=timeout) as response:
                return ET.fromstring(response.read())
        except Exception:
            return None
    info = query("query/device-info")
    active = query("query/active-app")
    power = ((info.findtext("power-mode") or "").strip() or None) if info is not None else None
    if active is None:
        return power, "?"  # Unreadable: unknown, not "home".
    app = active.find("app")
    return power, (app.get("id") or None) if app is not None else None


def roku_shows_airplay(host, timeout=2.0):
    """True: the Roku's active app or media player is AirPlay (586995); False: on and
    showing something else, or off; None: ECP unreadable (no verdict)."""
    power, active = roku_now(host, timeout)
    if power and power != "PowerOn":
        return False
    if active == AIRPLAY_PLUGIN:
        return True
    try:
        with urllib.request.urlopen(f"http://{host}:{ROKU_PORT}/query/media-player", timeout=timeout) as response:
            plugin = ET.fromstring(response.read()).find("plugin")
    except Exception:
        return None if active == "?" else False
    if plugin is not None and plugin.get("id") == AIRPLAY_PLUGIN:
        return True
    return None if active == "?" else False


class CappedHandler(logging.StreamHandler):
    """A log handler that stops after `limit` bytes (one notice), so a cast held for days
    can't grow its log without bound."""

    def __init__(self, stream, limit=LOG_LIMIT):
        super().__init__(stream)
        self.left = limit

    def emit(self, record):
        if self.left <= 0:
            return
        size = len(self.format(record)) + 1
        self.left -= size
        if self.left <= 0:
            self.stream.write(f"log capped at {LOG_LIMIT} bytes\n")
            self.flush()
            return
        super().emit(record)


# ---------------------------------------------------------------- scan

async def scan(args):
    loop = asyncio.get_running_loop()
    confs = await pyatv.scan(loop, timeout=args.timeout, protocol=Protocol.AirPlay)
    found = {}
    for conf in confs:
        info = target_info(conf)
        if info:
            found.setdefault(info["key"], info)
    print(json.dumps(list(found.values()), ensure_ascii=False))
    return 0


# ---------------------------------------------------------------- pairing

async def pair_start(args):
    directory = private_dir(args.dir)
    key = args.key
    status_file, pin_file = directory / f"{key}.pair.json", directory / f"{key}.pin"
    started = int(time.time())
    pin_file.unlink(missing_ok=True)

    def status(state, **extra):
        write_json(status_file, {"pid": os.getpid(), "key": key, "started": started, "state": state, **extra})

    status("starting")
    try:
        conf, info = await locate(args.host, key)
    except Exception as error:
        conf, info = None, {"error": f"{type(error).__name__}: {error}"}
    if conf is None:
        status("failed", code="unreachable",
               error=f"the AirPlay receiver isn't answering at {args.host}" + (f" ({info['error']})" if info else ""))
        return 1
    loop = asyncio.get_running_loop()
    pairing = await pyatv.pair(conf, Protocol.AirPlay, loop, name=args.name)
    pinned = False
    try:
        await pairing.begin()
        status("waiting", host=info["host"])
        deadline = time.monotonic() + PAIR_WAIT
        while not pin_file.exists():
            if time.monotonic() >= deadline:
                status("expired", code="pair_expired", error=f"no PIN within {PAIR_WAIT} s")
                return 1
            await asyncio.sleep(0.2)
        pin = pin_file.read_text().strip()
        pin_file.unlink(missing_ok=True)
        if not pin.isdigit():
            status("failed", code="bad_pin", error="the PIN is 4 digits")
            return 1
        pairing.pin(int(pin))
        pinned = True
        await pairing.finish()
        if not pairing.has_paired or not pairing.service.credentials:
            status("failed", code="bad_pin", error="the TV didn't accept the PIN")
            return 1
        write_private(directory / f"{key}.cred", pairing.service.credentials)
        status("paired")
        return 0
    except (exceptions.PairingError, exceptions.AuthenticationError) as error:
        status("failed", code="bad_pin" if pinned else "pair_failed", error=f"{type(error).__name__}: {error}")
        return 1
    except Exception as error:
        status("failed", code="pair_expired" if pinned else "unreachable", error=f"{type(error).__name__}: {error}")
        return 1
    finally:
        await pairing.close()


# ---------------------------------------------------------------- cast daemon

class Cast:
    """One AirPlay session held open: see the module docstring."""

    def __init__(self, args):
        self.args = args
        self.key = args.key
        self.host = args.host
        self.file = private_dir(args.dir) / f"{self.key}.cast.json"
        self.started = time.time()
        self.state, self.error, self.code, self.extra = "starting", None, None, {}
        self.done = None  # asyncio.Event: the session is over (reason in self.reason).
        self.reason = None
        self.on_purpose = False  # SIGTERM: stopping, no fallback.
        self.armed = True  # SIGHUP clears: no fallback.
        self.reached = False  # Got to "playing".
        self.side = None  # Who ended it: "receiver" (never a fallback) or "sender".
        self.last_ok = (time.time(), time.monotonic())  # Last good feedback (wall, monotonic).
        self.task = None
        self.rtsp = None
        self.stream_id = None
        self.watchers = []

    def write(self, state=None, **extra):
        if state:
            self.state = state
        self.extra.update(extra)
        data = {"pid": os.getpid(), "tv": self.args.tv, "key": self.key, "host": self.host,
                "started": int(self.started), "state": self.state}
        if self.error:
            data["error"] = self.error
        if self.code:
            data["code"] = self.code
        try:
            write_json(self.file, dict(data, **self.extra))
        except OSError as error:
            log.warning("couldn't write %s: %s", self.file, error)

    def lose(self, reason, side="sender"):
        """The session is over: `side` "receiver" (the TV ended it: the user left AirPlay,
        the item stopped) or "sender" (the network / this Mac: may fall back)."""
        if self.done is not None and not self.done.is_set():
            self.reason, self.side = reason, side
            self.done.set()

    def move_cred_aside(self):
        """KEY.cred → KEY.cred.rejected (still 0600): tv then sees the TV as unpaired."""
        cred = self.args.dir / f"{self.key}.cred"
        try:
            cred.replace(cred.with_name(f"{self.key}.cred.rejected"))
        except OSError:
            pass

    def rejected(self, error, move=True):
        """CastError for credentials the receiver won't take (its pairing was reset). The
        stored pairing is moved aside, so tv shows the TV as needing a PIN. Never puts the
        exception's text (it may carry the credentials) anywhere."""
        if move:
            self.move_cred_aside()
        return CastError(f"the TV no longer accepts this Mac's AirPlay pairing — pair again ({type(error).__name__})",
                         "pair_required")

    async def verified(self, step):
        """Await a step that does pair-verify (+ the first SETUP), mapping a rejection of our
        credentials to code pair_required."""
        try:
            return await step
        except (exceptions.AuthenticationError, exceptions.InvalidResponseError, exceptions.InvalidCredentialsError,
                exceptions.PairingError, KeyError) as error:
            raise self.rejected(error)
        except exceptions.HttpError as error:
            if error.status_code in (403, 470):
                raise self.rejected(error)
            raise
        except TimeoutError as error:  # Often a silent refusal; keep the pairing, it may be the network.
            raise self.rejected(error, move=False)

    # Signals.
    def stop(self):
        log.info("stop requested")
        self.on_purpose = True
        self.lose("stopped")
        if not self.reached and self.task is not None:
            self.task.cancel()  # Still starting: don't finish the handshake.

    def disarm(self):
        log.info("fallback disarmed")
        self.armed = False

    def control(self, rate):
        asyncio.get_running_loop().create_task(self.set_rate(rate))

    async def set_rate(self, rate):
        if not self.reached or self.done.is_set():
            return
        try:
            if self.stream_id is not None:
                resp = await self.command({"type": "setRate", "rate": rate})
            else:
                resp = await self.rtsp.connection.post(f"/rate?value={rate:.6f}", allow_error=True)
            if resp is not None and resp.code == 200:
                self.write("paused" if rate == 0 else "playing")
            else:
                log.warning("setRate %s -> %s", rate, getattr(resp, "code", None))
        except Exception as error:
            log.warning("setRate %s failed: %s", rate, error)

    def on_event(self, request):
        """A receiver report: playbackState playing/paused → state; a playbackState that
        means the item is over → the session ends (receiver side). Notifications (~1/s)
        are logged at DEBUG only."""
        try:
            data = decode_event(request.body)
            kind, name = event_kind(data)
            if kind != "playbackState":
                log.log(logging.DEBUG if kind == "notification" else logging.INFO, "receiver event: %s", short(data))
                return
            log.info("receiver playbackState %s", name)
            verdict = playback_verdict(name)
            if verdict == "over":
                self.lose(f"the TV reported playback {name}", "receiver")
            elif verdict and self.reached and self.state in ("playing", "paused") and verdict != self.state:
                self.write(verdict)
        except Exception as error:
            log.warning("unreadable receiver event: %s", error)

    async def command(self, command):
        return await self.rtsp.exchange("POST", uri="/command", content_type="application/x-apple-binary-plist",
                                        headers={"X-Apple-StreamID": self.stream_id}, body=command_body(command),
                                        allow_error=True)

    async def feedback(self):
        """POST /feedback every 2 s (the receiver ends a silent session); 3 failures in a
        row = the session is gone."""
        failures = 0
        while not self.done.is_set():
            try:
                resp = await self.rtsp.feedback(allow_error=True)
                if not 200 <= resp.code < 300:
                    raise exceptions.HttpError(f"HTTP {resp.code}", resp.code)
                failures = 0
                self.last_ok = (time.time(), time.monotonic())
            except Exception as error:
                failures += 1
                log.warning("feedback failed (%d): %s", failures, error)
                if failures >= FEEDBACK_FAILURES:
                    self.lose(f"feedback failed {failures}x ({error})", "sender")
                    return
            await asyncio.sleep(FEEDBACK_INTERVAL)

    async def watch_roku(self):
        """On a Roku: every ROKU_POLL s, is the TV still showing AirPlay? Two polls in a row
        saying no (another app, home screen, off) = the user left AirPlay: the session ends
        on the receiver side (no fallback). Unreadable ECP gives no verdict."""
        loop = asyncio.get_running_loop()
        misses = 0
        while not self.done.is_set():
            await asyncio.sleep(ROKU_POLL)
            if not self.reached or self.done.is_set():
                continue
            showing = await loop.run_in_executor(None, roku_shows_airplay, self.host)
            if showing is False:
                misses += 1
                if misses >= ROKU_MISSES:
                    self.lose("the Roku isn't showing AirPlay any more", "receiver")
                    return
            elif showing:
                misses = 0

    async def watch_v1(self):
        """Video v1 has no event channel: poll /playback-info for an error / a dead link."""
        failures = 0
        while not self.done.is_set():
            await asyncio.sleep(FEEDBACK_INTERVAL)
            try:
                resp = await self.rtsp.connection.get("/playback-info", allow_error=True)
                parsed = decode_bplist_from_body(resp) if resp.body else {}
                failures = 0
                if isinstance(parsed, dict) and "error" in parsed:
                    self.lose(f"receiver error {parsed['error']}", "receiver")
                    return
            except Exception as error:
                failures += 1
                if failures >= FEEDBACK_FAILURES:
                    self.lose(f"playback-info failed {failures}x ({error})")
                    return

    async def start_v2(self, protocol, timing_port, deviceid, url):
        await self.verified(protocol._setup_base(timing_port))  # pair-verify, SETUP, event channel
        self.watchers.append(asyncio.create_task(self.feedback()))
        await self.rtsp.record()
        resp = await self.rtsp.setup(body={"streams": [{
            "type": 130, "controlType": 1,
            "channelID": f"{deviceid.upper()}-RCS-2",
            "clientUUID": str(uuid.uuid4()).upper(),
            "clientTypeUUID": CLIENT_TYPE_UUID,
        }]})
        streams = decode_bplist_from_body(resp).get("streams") or [{}]
        self.stream_id = streams[0].get("streamID")
        if self.stream_id is None:
            raise CastError("the receiver didn't open a remote-control stream", "refused")
        log.info("remote-control stream %s", self.stream_id)
        invalid = {"flags": 0, "value": 0, "epoch": 0, "timescale": 0}
        item = {"uuid": str(uuid.uuid4()).upper(), "Content-Location": url, "mediaType": "streaming",
                "timeToPausePlayback": invalid, "timeToPauseBuffering": invalid,
                "playbackRestrictions": 0, "referenceRestrictions": 3, "supportsIntegratedTimeline": False,
                "allowedCommonMediaClientDataKeys": 0, "snapTimeToPausePlayback": False,
                "clientBundleID": "co.mackhaymond.tv"}
        for command in ({"type": "insertPlayQueueItem", "item": item},
                        {"type": "setProperty", "property": "actionAtItemEnd", "value": 1},
                        {"type": "setRate", "rate": 1.0}):
            resp = await self.command(command)
            log.info("%s -> %s", command["type"], resp.code)
            if resp.code != 200:
                raise CastError(f"the receiver refused {command['type']} (HTTP {resp.code})", "refused")

    async def session(self):
        """Locate, connect, cast, hold until the session ends. Raises CastError."""
        conf, info = await locate(self.host, self.key)
        if conf is None:
            raise CastError(f"the AirPlay receiver isn't answering at {self.host}", "unreachable")
        self.host = info["host"]
        self.write()
        service = conf.get_service(Protocol.AirPlay)
        cred_file = self.args.dir / f"{self.key}.cred"
        credentials = cred_file.read_text().strip() if cred_file.exists() else None
        if not credentials and info["needs_pairing"]:
            raise CastError("not paired with this TV", "pair_required")
        if not (info["video_v1"] or info["video_v2"]):
            raise CastError("this receiver doesn't take video", "unsupported")
        context = StreamContext()
        try:
            context.credentials = parse_credentials(credentials)
        except Exception:  # Never show the error: InvalidCredentialsError's message is the credential.
            self.move_cred_aside()
            raise CastError("the stored AirPlay pairing is damaged — pair again", "pair_required") from None
        connection = await http_connect(self.host, service.port)
        lost = connection.connection_lost

        def connection_lost(exc):
            lost(exc)
            self.lose(f"connection closed ({exc or 'by the receiver'})", "sender" if exc else "receiver")
        connection.connection_lost = connection_lost
        self.rtsp = rtsp.RtspSession(connection)
        protocol = None
        try:
            async with timing_server(self.rtsp) as server:
                if info["video_v2"]:
                    protocol = airplayv2.AirPlayV2(context, self.rtsp)
                    await self.start_v2(protocol, server.port, info["deviceid"], self.args.url)
                else:
                    service.credentials = credentials
                    major = get_protocol_version(service, AirPlayVersion.Auto)
                    cls = airplayv1.AirPlayV1 if major == AirPlayMajorVersion.AirPlayV1 else airplayv2.AirPlayV2
                    protocol = cls(context, self.rtsp)
                    resp = await self.verified(protocol.play_url(server.port, self.args.url, 0.0))
                    log.info("/play -> %s", resp.code)
                    if resp.code >= 400:
                        raise CastError(f"the receiver refused /play (HTTP {resp.code})", "refused")
                    self.watchers.append(asyncio.create_task(self.watch_v1()))
                try:
                    await asyncio.wait_for(self.done.wait(), SETTLE)
                except TimeoutError:
                    pass
                if self.done.is_set():
                    if self.on_purpose:
                        return
                    raise CastError(f"the receiver dropped the cast ({self.reason})", "dropped")
                self.reached = True
                self.write("playing")
                log.info("playing")
                if self.args.serial:
                    self.watchers.append(asyncio.create_task(self.watch_roku()))
                await self.done.wait()
        finally:
            for watcher in self.watchers:
                watcher.cancel()
            if protocol is not None:
                try:
                    protocol.teardown()
                except Exception:
                    pass
            connection.close()

    def should_fallback(self):
        """Lost on the sender/network side on a Roku after playing, armed, no `tv off` since
        we started, the Mac didn't sleep since the last good feedback, and the Roku is on and
        showing home or AirPlay (not something the user picked)."""
        if self.on_purpose or not self.armed or not self.reached or not self.args.serial or not self.args.tv_cmd:
            return False
        if self.side != "sender":
            log.info("no fallback: the TV ended the session (%s)", self.reason)
            return False
        # A sender-side loss is often this Mac's Wi-Fi dropping: the Roku can't be told
        # anything until it answers again, so wait for it (caffeinate still holds).
        deadline = time.monotonic() + FALLBACK_WAIT
        while roku_now(self.host)[0] is None:
            if time.monotonic() >= deadline:
                log.info("no fallback: the Roku didn't answer within %g s", FALLBACK_WAIT)
                return False
            time.sleep(3)
        wall, mono = self.last_ok
        if (time.time() - wall) - (time.monotonic() - mono) > SLEPT:
            log.info("no fallback: the Mac slept since the cast was last alive")
            return False
        if self.args.stop_file:
            try:
                if os.stat(self.args.stop_file).st_mtime >= self.started:
                    log.info("no fallback: the TV was turned off")
                    return False
            except OSError:
                pass
        power, active = roku_now(self.host)
        if power and power != "PowerOn":
            log.info("no fallback: the Roku is %s", power)
            return False
        if active not in (None, "?", AIRPLAY_PLUGIN):
            log.info("no fallback: the Roku shows app %s", active)
            return False
        return True

    def fallback(self):
        command = [*json.loads(self.args.tv_cmd), "--tv", self.args.serial, "b", "--via", "app", "--fallback"]
        log.info("fallback: %s", " ".join(command))
        try:
            subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=sys.stdout, stderr=sys.stderr,
                             start_new_session=True)
            return True
        except OSError as error:
            log.warning("fallback failed to start: %s", error)
            return False

    async def run(self):
        global CAST
        CAST = self
        loop = asyncio.get_running_loop()
        self.done = asyncio.Event()
        for sig, handler in ((signal.SIGTERM, self.stop), (signal.SIGINT, self.stop), (signal.SIGHUP, self.disarm),
                             (signal.SIGUSR1, lambda: self.control(0.0)), (signal.SIGUSR2, lambda: self.control(1.0))):
            loop.add_signal_handler(sig, handler)
        self.write("starting")
        if CAFFEINATE:
            try:
                subprocess.Popen([CAFFEINATE, "-i", "-w", str(os.getpid())], stdin=subprocess.DEVNULL,
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            except OSError as error:
                log.warning("caffeinate: %s", error)
        self.task = asyncio.current_task()
        try:
            await self.session()
        except asyncio.CancelledError:
            if not self.on_purpose:
                raise
        except CastError as error:
            self.error, self.code = str(error), error.code
            log.warning("cast failed: %s", error)
            self.write("failed")
            return 1
        except Exception as error:
            self.error, self.code = f"{type(error).__name__}: {error}", "failed"
            log.warning("cast failed: %s", self.error)
            self.write("failed")
            return 1
        if self.on_purpose:
            self.write("ended")
            return 0
        if self.side == "receiver":  # The TV ended it (the user left AirPlay): no fallback.
            self.error, self.code = f"the cast ended: {self.reason}", "ended"
            log.info("%s", self.error)
            self.write("ended", fallback=False)
            return 0
        self.error, self.code = f"the cast ended: {self.reason}", "dropped"
        log.warning("%s", self.error)
        fell_back = self.should_fallback() and self.fallback()
        self.write("failed", fallback=bool(fell_back))
        return 1


async def cast(args):
    return await Cast(args).run()


# ---------------------------------------------------------------- main

def main(argv=None):
    parser = argparse.ArgumentParser(prog="airplay.py", description="AirPlay helper for tv")
    parser.add_argument("--dir", type=Path, default=DEFAULT_DIR, help="state dir (credentials, cast/pair state)")
    commands = parser.add_subparsers(dest="cmd", required=True)
    p = commands.add_parser("scan")
    p.add_argument("--timeout", type=float, default=3.0)
    p = commands.add_parser("pair-start")
    p.add_argument("host")
    p.add_argument("key")
    p.add_argument("--name", default=f"tv on {socket.gethostname().split('.')[0]}")
    p = commands.add_parser("cast")
    p.add_argument("host")
    p.add_argument("key")
    p.add_argument("url")
    p.add_argument("--tv", default=None, help="tv's id for this TV (written to cast.json)")
    p.add_argument("--serial", default=None, help="Roku serial: enables the app fallback")
    p.add_argument("--stop-file", default=None, help="`tv off` touches it: no fallback after")
    p.add_argument("--tv-cmd", default=None, help="JSON argv prefix that runs tv (for the fallback)")
    args = parser.parse_args(argv)
    # A parent that spawned us from a thread with signals blocked (a GCD worker) passes its
    # mask down: unblock the ones the cast daemon is controlled by, or stop/disarm/pause
    # would never arrive.
    signal.pthread_sigmask(signal.SIG_UNBLOCK, {signal.SIGTERM, signal.SIGINT, signal.SIGHUP,
                                                signal.SIGUSR1, signal.SIGUSR2})
    handler = CappedHandler(sys.stderr)
    handler.setFormatter(logging.Formatter("%(asctime)s %(name)s %(message)s"))
    logging.basicConfig(level=logging.INFO, handlers=[handler])
    # pyatv's own logging stays at WARNING: its debug output carries pairing material.
    logging.getLogger("pyatv").setLevel(logging.WARNING)
    if args.cmd == "scan":
        return asyncio.run(scan(args))
    if args.cmd == "pair-start":
        return asyncio.run(pair_start(args))
    log.info("cast %s %s pid %d", args.host, args.key, os.getpid())
    return asyncio.run(cast(args))


if __name__ == "__main__":
    sys.exit(main())

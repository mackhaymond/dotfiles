#!/usr/bin/env python3
"""airplay.py — the AirPlay half of `tv`. Runs with ~/.local/share/tv/airplay-venv/bin/python
(pyatv lives there); `tv` itself stays stdlib-only and shells out to this.

  airplay.py [--dir D] scan [--timeout S]
      Every AirPlay receiver answering mDNS _airplay._tcp within S s, as a JSON list on
      stdout: {"deviceid", "key", "name", "host", "port", "model", "manufacturer",
      "integrator", "features", "video_v1", "video_v2", "needs_pairing", "companion",
      "companion_port", "appletv"}. `tv` keeps the TVs (drops Macs, iPhones, speakers and
      receivers without video). "appletv": an Apple TV that also offers Companion
      (_companion-link._tcp, the remote-control protocol): `tv` drives it as an Apple TV.
  airplay.py [--dir D] pair-start HOST KEY [--name N] [--steps airplay|companion[,airplay]]
      Pairing, run detached by `tv pair`: for each step (default: airplay) begin() (the TV
      shows a PIN), wait up to 120 s for the PIN in D/KEY.pin, finish(), store the
      credentials (airplay: D/KEY.cred, companion: D/KEY.companion.cred; 0600). Progress in
      D/KEY.pair.json: {"pid", "key", "started", "steps", "step", "round" (1-based step
      number), "state": "starting" | "waiting" | "checking" (a PIN was read) | "paired" |
      "failed" | "expired", "code"?, "error"?, "airplay_error"?}. D/KEY.pin is cleared at the
      start of each step. A follow-up step that can't begin (an Apple TV that won't pair
      AirPlay) still ends "paired", with "airplay_error". begin and finish must happen in one
      process: the PIN belongs to the live pairing session.
  airplay.py [--dir D] cast HOST KEY URL [--tv ID] [--feed plus|full] [--serial S] [--stop-file F]
                            [--tv-cmd JSON] [--appletv]
      The cast daemon, spawned detached by `tv b`: hands URL to the receiver and holds the
      session (closing the connection stops playback). State in D/KEY.cast.json:
      {"pid", "tv", "key", "host", "started", "url", "feed"?, "state": "starting" |
      "playing" | "paused" | "ended" | "failed", "error"?, "code"?, "fallback"?}: url and
      feed (tv's name for that URL: "plus" BTV+, "full" full screen) let tv tell which feed
      a running cast plays, so a start of the other feed replaces it. Keeps the Mac from
      idle-sleeping while alive (caffeinate -i -w <pid>). --appletv: the receiver is an
      Apple TV (prefer video v1 /play, then v2; the fallback checks it over Companion
      instead of Roku ECP). The fallback (an app) is always BTV+, whatever the feed.
  airplay.py [--dir D] atv HOST KEY [--label NAME] status | keys NAME... | bloomberg [...]
      One Apple TV command over Companion (+ the AirPlay-tunnelled MRP channel for "what is
      playing", when D/KEY.cred exists): connect (D/KEY.companion.cred), act, print one JSON
      object, exit (0 ok, 1 not). See atv_command. Errors: {"ok": false, "code", "error"},
      code pair_required (not paired / pairing rejected: the credentials are moved aside),
      unreachable, unsupported, app_missing, off, usage, failed.

KEY is the receiver's deviceid, lowercase hex without colons (10:21:23:9B:80:55 ->
1021239b8055). Every command first finds the receiver at HOST by unicast mDNS and checks
that it still is KEY (else a multicast scan for KEY): credentials only go to that device.
(atv reuses the services last found at HOST, D/KEY.atv.json; pair-verify is mutual and
sends no secret, and a refusal there is only believed — the pairing moved aside — after
a fresh lookup has confirmed KEY.)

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
from concurrent.futures import ThreadPoolExecutor
import json
import logging
import os
from pathlib import Path
import plistlib
import re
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
from pyatv.const import FeatureName, FeatureState, PairingRequirement, PowerState, Protocol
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
# Apple TV (Companion).
STEP_PAUSE = 1.5  # s between a pairing step and the next (the TV closes the first PIN dialog)
STATUS_SETTLE = float(os.environ.get("TV_APPLETV_SETTLE") or 0.6)  # s for MRP to report the app
WAKE_SETTLE = 1.5  # s after waking a sleeping Apple TV before launching on it
VOLUME_WAIT = 1.5  # s for the Apple TV to say whether it controls the volume
KEY_GAP = 0.12  # s between keys of one command
NAV_KEYS = ("up", "down", "left", "right", "select", "menu", "home", "play_pause", "play", "pause",
            "skip_forward", "skip_backward")
ATV_KEYS = NAV_KEYS + ("on", "off", "power", "volume_up", "volume_down", "mute")
# Errors from connecting with credentials the device won't take.
AUTH_ERRORS = (exceptions.AuthenticationError, exceptions.InvalidCredentialsError, exceptions.PairingError,
               exceptions.InvalidResponseError)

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
    companion = conf.get_service(Protocol.Companion)
    model = properties.get("model") or (companion.properties.get("rpmd") if companion else None)
    return {"deviceid": deviceid.upper(), "key": key_of(deviceid), "name": conf.name, "host": str(conf.address),
            "port": service.port, "model": model,
            "manufacturer": properties.get("manufacturer"), "integrator": properties.get("integrator"),
            "features": hex(features),
            "video_v1": bool(features & VIDEO_V1), "video_v2": bool(features & VIDEO_V2),
            "needs_pairing": needs_pairing(service),
            "companion": companion is not None, "companion_port": companion.port if companion else None,
            "appletv": companion is not None and (model or "").startswith("AppleTV")}


def cred_path(directory, key, protocol):
    """Where a pairing is stored: "airplay" D/KEY.cred, "companion" D/KEY.companion.cred."""
    return Path(directory) / (f"{key}.cred" if protocol == "airplay" else f"{key}.{protocol}.cred")


def read_cred(path):
    try:
        return path.read_text().strip() or None
    except OSError:
        return None


def move_aside(path):
    """A pairing the device rejected → <name>.rejected (still 0600): tv shows it unpaired."""
    try:
        path.replace(path.with_name(path.name + ".rejected"))
    except OSError:
        pass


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


async def locate(host, key, timeout=LOCATE_TIMEOUT, protocol=Protocol.AirPlay, multicast=True):
    """(pyatv config, scan entry) of receiver KEY: asked at HOST first (unicast), else found
    by a multicast scan (it may have a new address; multicast=False: not). (None, None) if
    it doesn't answer. protocol: the services to look for (a Protocol or a set; AirPlay is
    always needed)."""
    loop = asyncio.get_running_loop()
    for hosts in ([host], None) if host and multicast else ([host],) if host else (None,):
        confs = await pyatv.scan(loop, timeout=timeout, protocol=protocol, hosts=hosts)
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
    confs = await pyatv.scan(loop, timeout=args.timeout, protocol={Protocol.AirPlay, Protocol.Companion})
    found = {}
    for conf in confs:
        info = target_info(conf)
        if info:
            found.setdefault(info["key"], info)
    print(json.dumps(list(found.values()), ensure_ascii=False))
    return 0


# ---------------------------------------------------------------- pairing

PAIR_PROTOCOLS = {"airplay": Protocol.AirPlay, "companion": Protocol.Companion}


async def pair_start(args):
    directory = private_dir(args.dir)
    key = args.key
    status_file, pin_file = directory / f"{key}.pair.json", directory / f"{key}.pin"
    started = int(time.time())
    steps = [step for step in (getattr(args, "steps", None) or "airplay").split(",") if step]
    if not steps or any(step not in PAIR_PROTOCOLS for step in steps):
        print("pair-start: --steps takes airplay / companion", file=sys.stderr)
        return 2
    current = {"step": steps[0], "round": 1}
    pin_file.unlink(missing_ok=True)

    def status(state, **extra):
        write_json(status_file, {"pid": os.getpid(), "key": key, "started": started, "steps": steps, **current,
                                 "state": state, **extra})

    status("starting")
    wanted = {PAIR_PROTOCOLS[step] for step in steps} | {Protocol.AirPlay}
    try:
        conf, info = await locate(args.host, key, protocol=wanted if len(wanted) > 1 else Protocol.AirPlay)
    except Exception as error:
        conf, info = None, {"error": f"{type(error).__name__}: {error}"}
    if conf is None:
        status("failed", code="unreachable",
               error=f"the AirPlay receiver isn't answering at {args.host}" + (f" ({info['error']})" if info else ""))
        return 1
    for number, step in enumerate(steps, 1):
        current.update(step=step, round=number)
        if number > 1:
            await asyncio.sleep(STEP_PAUSE)
        verdict = await pair_step(conf, step, cred_path(directory, key, step), pin_file, status, info["host"],
                                  args.name, follow_up=number > 1)
        if verdict == "skipped":  # A follow-up the device won't do: what is paired stays paired.
            return 0
        if verdict != "paired":
            return 1
    status("paired")
    return 0


async def pair_step(conf, step, cred_file, pin_file, status, host, name, follow_up=False):
    """One pairing (PIN shown → PIN read from pin_file → credentials in cred_file). Writes
    the failure status itself. "paired" / "failed" / "skipped" (a follow-up step that
    couldn't begin: status "paired" with airplay_error, since the first step did pair)."""
    protocol = PAIR_PROTOCOLS[step]
    if conf.get_service(protocol) is None:
        if follow_up:
            status("paired", airplay_error=f"no {step} service")
            return "skipped"
        status("failed", code="pair_failed", error=f"the device doesn't offer {step} pairing")
        return "failed"
    loop = asyncio.get_running_loop()
    pairing = None
    pinned = False
    # A PIN typed for the previous step (a double submit) must not be taken for this one.
    pin_file.unlink(missing_ok=True)
    try:
        pairing = await pyatv.pair(conf, protocol, loop, name=name)
        try:
            await pairing.begin()
        except Exception as error:
            if follow_up:
                log.warning("%s pairing didn't begin: %s", step, type(error).__name__)
                status("paired", airplay_error=f"{type(error).__name__}: {error}")
                return "skipped"
            raise
        pin_file.unlink(missing_ok=True)
        status("waiting", host=host)
        deadline = time.monotonic() + PAIR_WAIT
        while not pin_file.exists():
            if time.monotonic() >= deadline:
                status("expired", code="pair_expired", error=f"no PIN within {PAIR_WAIT} s")
                return "failed"
            await asyncio.sleep(0.2)
        pin = pin_file.read_text().strip()
        pin_file.unlink(missing_ok=True)
        # Not "waiting" any more: a second `tv pair --pin` now waits for this verdict
        # instead of leaving a PIN behind for the next step.
        status("checking", host=host)
        if not pin.isdigit():
            status("failed", code="bad_pin", error="the PIN is 4 digits")
            return "failed"
        pairing.pin(int(pin))
        pinned = True
        await pairing.finish()
        if not pairing.has_paired or not pairing.service.credentials:
            status("failed", code="bad_pin", error="the TV didn't accept the PIN")
            return "failed"
        write_private(cred_file, pairing.service.credentials)
        return "paired"
    except (exceptions.PairingError, exceptions.AuthenticationError) as error:
        # A PIN dialog that timed out on the TV isn't a wrong PIN.
        timed_out = any(isinstance(e, TimeoutError) for e in causes(error))
        code = "pair_expired" if pinned and timed_out else "bad_pin" if pinned else "pair_failed"
        status("failed", code=code, error=f"{type(error).__name__}: {error}")
        return "failed"
    except Exception as error:
        status("failed", code="pair_expired" if pinned else "unreachable", error=f"{type(error).__name__}: {error}")
        return "failed"
    finally:
        if pairing is not None:
            await pairing.close()


# ---------------------------------------------------------------- Apple TV (Companion)
# An Apple TV is driven over Companion (_companion-link._tcp, paired with a PIN: power,
# remote keys, app list and launch, volume when it controls the TV's). "What is playing"
# (device state, app) only comes over MRP, which tvOS tunnels through AirPlay and pyatv
# only opens with HAP AirPlay credentials (pyatv.protocols.airplay.utils
# .is_remote_control_supported) — hence `tv pair` pairs AirPlay after Companion. Without
# them everything works but "live" is unknown (null).
# The two sides are connected as two separate pyatv connections, concurrently: a failure
# is then always pinned on the protocol that had it (only that pairing is ever moved
# aside), and the slower AirPlay/MRP side costs no time on top of Companion.
# Where the Apple TV's services were last found (ports + TXT, nothing secret) is kept in
# D/KEY.atv.json: the next command connects straight away, without an mDNS lookup.

CLOSE_WAIT = 1.0  # s to let the connections close (after the answer is out)
VOLUME_EVENT_WAIT = 1.0  # s for the new level after a volume key (absolute volume only)
BLOOMBERG_NAMES = ("bloomberg", "bloomberg tv", "bloomberg tv+", "bloomberg: business news")


def causes(error):
    """error, then what it was raised from / during: pyatv wraps auth failures (the AirPlay
    remote-control setup turns them into ProtocolError)."""
    chain = []
    while error is not None and all(error is not seen for seen in chain) and len(chain) < 10:
        chain.append(error)
        error = error.__cause__ or error.__context__
    return chain


def is_auth(error):
    """The device refused our credentials (somewhere in the error's chain)."""
    return any(isinstance(e, AUTH_ERRORS) for e in causes(error))


def auth_name(error):
    return next((type(e).__name__ for e in causes(error) if isinstance(e, AUTH_ERRORS)), type(error).__name__)


class Device:
    """A connected Apple TV: `companion` (power, keys, apps, volume) and `mrp` (what is
    playing; the AirPlay-tunnelled MRP connection) — None without the AirPlay pairing or
    when that side didn't connect."""

    def __init__(self, companion, mrp=None):
        self.companion, self.mrp = companion, mrp


def services_file(directory, key):
    return Path(directory) / f"{key}.atv.json"


def save_services(directory, key, conf):
    data = {"address": str(conf.address), "name": conf.name,
            "services": [{"protocol": s.protocol.name, "identifier": s.identifier, "port": s.port,
                          "properties": dict(s.properties)}
                         for s in conf.services if s.protocol in (Protocol.AirPlay, Protocol.Companion)]}
    try:
        write_json(services_file(directory, key), data)
    except (OSError, TypeError, ValueError) as error:
        log.info("couldn't keep the services: %s", error)


def cached_conf(directory, key, host):
    """A pyatv config from D/KEY.atv.json when it was found at `host`, else None."""
    from pyatv.conf import AppleTV as Config, ManualService
    try:
        data = json.loads(services_file(directory, key).read_text())
        if data.get("address") != host:
            return None
        import ipaddress
        conf = Config(ipaddress.ip_address(host), data.get("name") or key)
        for s in data["services"]:
            conf.add_service(ManualService(s["identifier"], Protocol[s["protocol"]], int(s["port"]), s["properties"]))
    except Exception:
        return None
    if conf.get_service(Protocol.Companion) is None or conf.get_service(Protocol.AirPlay) is None:
        return None
    return conf


def only(conf, protocol, credentials):
    """A copy of conf with just `protocol` enabled, carrying `credentials`."""
    from copy import deepcopy
    copy = deepcopy(conf)
    for service in copy.services:
        service.enabled = service.protocol == protocol
    copy.set_credentials(protocol, credentials)
    return copy


async def close_quietly(facade, wait=CLOSE_WAIT):
    if facade is None or isinstance(facade, BaseException):
        return
    try:
        tasks = facade.close()
        if tasks:
            await asyncio.wait(tasks, timeout=wait)
    except Exception:
        pass


async def atv_connect(args, quick=False):
    """(Device, {"metadata": bool, "airplay_error"?}) for Apple TV args.key at args.host.
    Companion and (with D/KEY.cred) AirPlay/MRP connect side by side. The services come
    from D/KEY.atv.json when they were found at this host, else from mDNS (quick: only
    asked at the host, no multicast search). CastError: pair_required (not paired, or the
    Companion pairing rejected: moved aside), unreachable, unsupported. An AirPlay side
    that fails only costs the metadata (its pairing is moved aside if it was refused)."""
    companion_file, airplay_file = cred_path(args.dir, args.key, "companion"), cred_path(args.dir, args.key, "airplay")
    companion_cred = read_cred(companion_file)
    if not companion_cred:
        raise CastError(f"not paired with {getattr(args, 'label', None) or 'this Apple TV'}", "pair_required")
    airplay_cred = read_cred(airplay_file)
    loop = asyncio.get_running_loop()
    conf = cached_conf(args.dir, args.key, args.host)
    fresh = conf is None
    while True:
        if conf is None:
            conf, _ = await locate(args.host, args.key, protocol={Protocol.AirPlay, Protocol.Companion},
                                   multicast=not quick)
            fresh = True
            if conf is None:
                raise CastError(f"the Apple TV isn't answering at {args.host}", "unreachable")
            if conf.get_service(Protocol.Companion) is None:
                raise CastError("this device doesn't offer Companion (remote control)", "unsupported")
        sides = [pyatv.connect(only(conf, Protocol.Companion, companion_cred), loop)]
        if airplay_cred:
            sides.append(pyatv.connect(only(conf, Protocol.AirPlay, airplay_cred), loop))
        results = await asyncio.gather(*sides, return_exceptions=True)
        companion, mrp = results[0], results[1] if len(results) > 1 else None
        if not isinstance(companion, BaseException):
            break
        await close_quietly(mrp)
        # Type names only: a credentials error's message can be the credentials.
        if is_auth(companion) and fresh:  # Kept services: maybe another device has the address now.
            move_aside(companion_file)
            raise CastError(f"the Apple TV no longer accepts this Mac's pairing — pair again "
                            f"({auth_name(companion)})", "pair_required") from None
        if fresh:
            raise CastError(f"couldn't connect to the Apple TV ({type(companion).__name__})", "unreachable") from None
        log.info("the kept services didn't work (%s): looking the Apple TV up", type(companion).__name__)
        services_file(args.dir, args.key).unlink(missing_ok=True)
        conf = None
    if fresh:
        save_services(args.dir, args.key, conf)
    notes = {"metadata": False}
    if isinstance(mrp, BaseException):
        notes["airplay_error"] = auth_name(mrp)
        log.warning("AirPlay/MRP side didn't connect (%s): no metadata", notes["airplay_error"])
        if is_auth(mrp) and fresh:
            move_aside(airplay_file)
        elif not fresh:  # Maybe the kept services are stale: looked up (and KEY checked) next time.
            services_file(args.dir, args.key).unlink(missing_ok=True)
        mrp = None
    elif mrp is not None:
        notes["metadata"] = True
    return Device(companion, mrp), notes


async def atv_close(dev, wait=CLOSE_WAIT):
    await asyncio.gather(close_quietly(dev.companion, wait), close_quietly(dev.mrp, wait))


def power_of(dev):
    """"on" / "off" / None. Companion first; where it says Unknown (tvOS versions that no
    longer answer FetchAttentionState) MRP's view, when it is connected."""
    for facade in (dev.companion, dev.mrp):
        if facade is None:
            continue
        try:
            state = facade.power.power_state
        except Exception:
            continue
        if state in (PowerState.On, PowerState.Off):
            return "on" if state == PowerState.On else "off"
    return None


async def now_playing(dev):
    """{"app", "app_name", "state"} from MRP (state: idle, loading, paused, playing,
    seeking, stopped); None without MRP (no AirPlay pairing)."""
    if dev.mrp is None:
        return None
    try:
        playing = await dev.mrp.metadata.playing()
    except Exception:
        return None
    try:
        app = dev.mrp.metadata.app
    except Exception:
        app = None
    state = getattr(playing, "device_state", None)
    return {"app": getattr(app, "identifier", None), "app_name": getattr(app, "name", None),
            "state": state.name.lower() if state is not None else None}


async def settled(dev, seconds=STATUS_SETTLE):
    """now_playing once MRP has reported an app (it arrives just after connecting), or
    after `seconds` whatever it says (nothing playing has no app)."""
    if dev.mrp is None:
        return None
    deadline = time.monotonic() + seconds
    while True:
        meta = await now_playing(dev)
        if meta is None or meta["app"] or time.monotonic() >= deadline:
            return meta
        await asyncio.sleep(0.1)


def is_bloomberg(meta, bundle):
    app, name = (meta or {}).get("app"), (meta or {}).get("app_name") or ""
    return bool(app) and (app == bundle or "bloomberg" in name.lower())


def pick_bloomberg(apps):
    """(bundle id, name) of the Bloomberg TV app among atv.apps.app_list(), or None: a
    name in BLOOMBERG_NAMES first, else the shortest one with "Bloomberg" in it; never
    Bloomberg Connects (an art-museum guide)."""
    def name(app):
        return " ".join((app.name or "").lower().split())
    hits = [app for app in apps if "bloomberg" in name(app) and "connect" not in name(app)]
    hits.sort(key=lambda app: (name(app) not in BLOOMBERG_NAMES, len(name(app))))
    return (hits[0].identifier, hits[0].name) if hits else None


def recipe(text):
    """TV_APPLETV_BBTV_KEYS: keys (ATV_KEYS) and pauses (seconds), comma/space separated."""
    steps = []
    for part in re.split(r"[,\s]+", text or ""):
        if not part:
            continue
        try:
            steps.append(float(part))
        except ValueError:
            if part.lower() not in ATV_KEYS:
                raise CastError(f"unknown key {part!r} in the key recipe", "usage")
            steps.append(part.lower())
    return steps


def available(facade, feature):
    try:
        return facade.features.get_feature(feature).state == FeatureState.Available
    except Exception:
        return False


async def volume(dev, name, label):
    """volume_up / volume_down when the Apple TV controls the TV's volume, else code
    unsupported. With MRP: VolumeUp/VolumeDown available = it has a volume channel
    (relative for HDMI-CEC / IR, absolute for e.g. a HomePod); Companion alone reports
    VolumeUp as always available, so there its pushed Volume flag decides. Absolute: the
    level is read back (≤ 1 s); relative: a key press, level None. TV_APPLETV_VOLUME=hid
    presses the key regardless."""
    if os.environ.get("TV_APPLETV_VOLUME") == "hid":
        await getattr(dev.companion.remote_control, name)()
        return {"volume": None}
    feature = FeatureName.VolumeUp if name == "volume_up" else FeatureName.VolumeDown

    def supported():
        return available(dev.mrp, feature) if dev.mrp is not None else available(dev.companion, FeatureName.Volume)
    deadline = time.monotonic() + VOLUME_WAIT
    while not supported():  # Reported just after connecting.
        if time.monotonic() >= deadline:
            raise CastError(f"Volume isn't available on {label} (it doesn't control the TV's volume)", "unsupported")
        await asyncio.sleep(0.1)
    source = dev.mrp if dev.mrp is not None else dev.companion
    if not available(source, FeatureName.Volume):  # Relative only: just the key.
        await getattr(dev.companion.remote_control, name)()
        return {"volume": None}
    try:  # Absolute: pyatv waits for the new level (up to 5 s); don't let N presses add up.
        await asyncio.wait_for(getattr(source.audio, name)(), VOLUME_EVENT_WAIT)
    except TimeoutError:
        pass
    try:
        return {"volume": round(source.audio.volume)}
    except Exception:
        return {"volume": None}


async def press(dev, name, label):
    """One key (ATV_KEYS). Extra result fields (volume)."""
    atv = dev.companion
    if name in NAV_KEYS:
        await getattr(atv.remote_control, name)()
    elif name == "on":
        await atv.power.turn_on()
    elif name == "off":
        await atv.power.turn_off()
    elif name == "power":  # Unknown power: wake (never turns anything off by guesswork).
        await (atv.power.turn_off() if power_of(dev) == "on" else atv.power.turn_on())
    elif name in ("volume_up", "volume_down"):
        return await volume(dev, name, label)
    elif name == "mute":
        raise CastError(f"Mute isn't available on {label}", "unsupported")
    else:
        raise CastError(f"unknown key {name!r}", "usage")
    return {}


async def atv_status(dev, notes, args):
    meta = await settled(dev)
    return {"ok": True, "power": power_of(dev), "metadata": meta is not None,
            "app": {"id": meta["app"], "name": meta["app_name"]} if meta and meta["app"] else None,
            "state": meta["state"] if meta else None}


async def atv_keys(dev, notes, args):
    names = [name.lower() for name in args.names]
    if not names or any(name not in ATV_KEYS for name in names):
        bad = next((n for n in names if n not in ATV_KEYS), None)
        raise CastError(f"unknown key {bad!r}" if bad else "no keys given", "usage")
    result = {"ok": True}
    for i, name in enumerate(names):
        if i:
            await asyncio.sleep(KEY_GAP)
        result.update(await press(dev, name, args.label))
    return result


async def wait_live(dev, bundle, seconds):
    """True once MRP shows the Bloomberg app playing; False at the deadline; None without
    metadata (no AirPlay pairing, or MRP never answered)."""
    if dev.mrp is None:
        return None
    deadline = time.monotonic() + seconds
    seen = False
    while True:
        meta = await now_playing(dev)
        seen = seen or meta is not None
        if meta and meta["state"] == "playing" and is_bloomberg(meta, bundle):
            return True
        if time.monotonic() >= deadline:
            return False if seen else None
        await asyncio.sleep(0.5)


async def atv_bloomberg(dev, notes, args):
    """Bloomberg live: wake (unless --no-wake: then an Apple TV that is off is code "off"),
    find the app (--bundle, the cached id, else app_list → pick_bloomberg; none →
    app_missing), already playing → that; else launch it, wait --wait s for MRP to show
    it playing; if MRP says it isn't, send the --keys recipe and wait --retry s more.
    {"ok", "bundle", "app_name", "live": true/false/null, "already"?, "keys_sent", "power"}."""
    label, atv = args.label, dev.companion
    steps = recipe(args.keys)
    power = power_of(dev)
    if power == "off" and args.no_wake:
        return {"ok": False, "code": "off", "error": f"{label} is off"}
    if power != "on" and not args.no_wake:  # Wake first: a sleeping Apple TV may not list apps.
        await atv.power.turn_on()
        if power == "off":
            await asyncio.sleep(WAKE_SETTLE)
    missing = {"ok": False, "code": "app_missing", "error": f"Install Bloomberg on {label} from the App Store"}
    bundle, name, apps = args.bundle, None, None
    if not bundle:
        apps = await atv.apps.app_list()
        hit = pick_bloomberg(apps)
        if not hit:
            return missing
        bundle, name = hit
    meta = await settled(dev) if power != "off" else None
    if meta and meta["state"] == "playing" and is_bloomberg(meta, bundle):
        return {"ok": True, "bundle": bundle, "app_name": name or meta.get("app_name"), "live": True,
                "already": True, "keys_sent": False, "power": power}
    try:
        await atv.apps.launch_app(bundle)
    except Exception as error:
        if apps is not None:
            raise
        log.info("launching the cached %s failed (%s): looking it up again", bundle, type(error).__name__)
        hit = pick_bloomberg(await atv.apps.app_list())
        if not hit:
            return missing
        bundle, name = hit
        await atv.apps.launch_app(bundle)
    live = await wait_live(dev, bundle, args.wait)
    sent = False
    if live is False and steps:  # MRP says it isn't playing: the app wants a press (Watch Live).
        for step in steps:
            if isinstance(step, float):
                await asyncio.sleep(step)
            else:
                await press(dev, step, label)
                await asyncio.sleep(0.4)
        sent = True
        live = await wait_live(dev, bundle, args.retry)
    return {"ok": True, "bundle": bundle, "app_name": name, "live": live, "keys_sent": sent, "power": power}


ATV_ACTIONS = {"status": atv_status, "keys": atv_keys, "bloomberg": atv_bloomberg}


async def atv_command(args):
    """`airplay.py atv`: one connection, one action, one JSON line on stdout (written
    before the connections are closed, so tv can go on at once).
      status     {"ok", "power": "on"|"off"|null, "metadata": bool, "app": {"id", "name"}|null,
                 "state": "playing"|"paused"|"idle"|"loading"|"seeking"|"stopped"|null}
      keys K...  ATV_KEYS in order; {"ok", "volume"?: 0-100|null after a volume key}
      bloomberg  see atv_bloomberg
    plus "airplay_error" when the AirPlay/MRP side didn't connect (no metadata).
    status is the picker's poll: the Apple TV is only asked at its address (no multicast
    search when it doesn't answer there)."""
    dev = None
    try:
        dev, notes = await atv_connect(args, quick=args.action == "status")
    except CastError as error:
        result = {"ok": False, "code": error.code, "error": str(error)}
    except Exception as error:
        result = {"ok": False, "code": "unreachable", "error": f"couldn't reach the Apple TV ({type(error).__name__})"}
    else:
        try:
            result = await ATV_ACTIONS[args.action](dev, notes, args)
        except CastError as error:
            result = {"ok": False, "code": error.code, "error": str(error)}
        except Exception as error:
            result = {"ok": False, "code": "failed", "error": f"{type(error).__name__}: {error}"}
        if notes.get("airplay_error"):
            result["airplay_error"] = notes["airplay_error"]
    print(json.dumps(result, ensure_ascii=False), flush=True)
    if dev is not None:
        await atv_close(dev)
    return 0 if result.get("ok") else 1


def appletv_power(directory, host, key, timeout=15):
    """The Apple TV's power ("on" / "off" / None) over Companion (+ MRP), from synchronous
    code that may itself be inside an event loop (the cast daemon's fallback check)."""
    async def check():
        dev, _ = await atv_connect(argparse.Namespace(dir=directory, host=host, key=key, label=None))
        try:
            return power_of(dev)
        finally:
            await atv_close(dev)
    pool = ThreadPoolExecutor(max_workers=1)
    try:
        return pool.submit(asyncio.run, check()).result(timeout=timeout)
    except Exception:
        return None
    finally:
        pool.shutdown(wait=False)


def answers(host, port, timeout=2.0):
    """Something accepts TCP connections at host:port."""
    try:
        socket.create_connection((host, port), timeout=timeout).close()
        return True
    except OSError:
        return False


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
        self.appletv = bool(getattr(args, "appletv", False))  # The receiver is an Apple TV.
        self.port = None  # The receiver's AirPlay port (once located).

    def write(self, state=None, **extra):
        if state:
            self.state = state
        self.extra.update(extra)
        data = {"pid": os.getpid(), "tv": self.args.tv, "key": self.key, "host": self.host,
                "started": int(self.started), "url": self.args.url, "state": self.state}
        if getattr(self.args, "feed", None):
            data["feed"] = self.args.feed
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
        """Video v1 has no event channel: poll /playback-info for an error / a dead link.
        Like pyatv's own player: "duration" is only there while something plays, so once it
        was seen, two answers without it = the TV stopped (receiver side). "rate" 0 / 1
        tracks pause / play done on the TV's own remote."""
        failures = 0
        seen, gone = False, 0
        while not self.done.is_set():
            await asyncio.sleep(FEEDBACK_INTERVAL)
            try:
                resp = await self.rtsp.connection.get("/playback-info", allow_error=True)
                parsed = decode_bplist_from_body(resp) if resp.body else {}
                failures = 0
                if not isinstance(parsed, dict):
                    continue
                if "error" in parsed:
                    self.lose(f"receiver error {parsed['error']}", "receiver")
                    return
                if "duration" in parsed:
                    seen, gone = True, 0
                    rate = parsed.get("rate")
                    if self.reached and isinstance(rate, (int, float)) and self.state in ("playing", "paused"):
                        state = "paused" if rate == 0 else "playing"
                        if state != self.state:
                            self.write(state)
                elif seen:
                    gone += 1
                    if gone >= 2:
                        self.lose("the TV stopped playing", "receiver")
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
        try:
            parse_credentials(credentials)
        except Exception:  # Never show the error: InvalidCredentialsError's message is the credential.
            self.move_cred_aside()
            raise CastError("the stored AirPlay pairing is damaged — pair again", "pair_required") from None
        self.port = service.port
        # Which flow: v2 when the receiver has it (Roku, LG, Samsung 404 pyatv's /play); an
        # Apple TV prefers pyatv's /play (v1, made for it) and tries v2 if /play is refused.
        if self.appletv and info["video_v1"]:
            modes = ["v1", "v2"] if info["video_v2"] else ["v1"]
        else:
            modes = ["v2"] if info["video_v2"] else ["v1"]
        for number, mode in enumerate(modes, 1):
            try:
                return await self.attempt(mode, service, credentials, info)
            except CastError as error:
                if error.code != "refused" or number == len(modes) or self.on_purpose or self.reached:
                    raise
                log.warning("video %s didn't work (%s): trying %s", mode, error, modes[number])
                self.watchers, self.stream_id = [], None

    async def attempt(self, mode, service, credentials, info):
        """One connection casting with video `mode` ("v1" / "v2"), held until the session
        ends. CastError "refused" when the receiver turns the flow down (session() may then
        try the other one: closing this connection doesn't end the session)."""
        context = StreamContext()
        context.credentials = parse_credentials(credentials)
        connection = await http_connect(self.host, service.port)
        lost = connection.connection_lost
        closing = []

        def connection_lost(exc):
            lost(exc)
            if not closing:
                self.lose(f"connection closed ({exc or 'by the receiver'})", "sender" if exc else "receiver")
        connection.connection_lost = connection_lost
        self.rtsp = rtsp.RtspSession(connection)
        protocol = None
        try:
            async with timing_server(self.rtsp) as server:
                if mode == "v2":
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
                if self.args.serial and not self.appletv:
                    self.watchers.append(asyncio.create_task(self.watch_roku()))
                await self.done.wait()
        finally:
            closing.append(True)
            for watcher in self.watchers:
                watcher.cancel()
            if protocol is not None:
                try:
                    protocol.teardown()
                except Exception:
                    pass
            connection.close()

    def receiver_answers(self):
        """The receiver is reachable again: a Roku's ECP answers; an Apple TV takes a TCP
        connection on its AirPlay port."""
        if self.appletv:
            return answers(self.host, self.port or 7000)
        return roku_now(self.host)[0] is not None

    def should_fallback(self):
        """Lost on the sender/network side on a Roku or Apple TV (--serial) after playing,
        armed, no `tv off` since we started, the Mac didn't sleep since the last good
        feedback, and the TV is on: a Roku showing home or AirPlay (not something the user
        picked); an Apple TV not reported off over Companion (unknown counts as on)."""
        if self.on_purpose or not self.armed or not self.reached or not self.args.serial or not self.args.tv_cmd:
            return False
        if self.side != "sender":
            log.info("no fallback: the TV ended the session (%s)", self.reason)
            return False
        # A sender-side loss is often this Mac's Wi-Fi dropping: the TV can't be told
        # anything until it answers again, so wait for it (caffeinate still holds).
        deadline = time.monotonic() + FALLBACK_WAIT
        while not self.receiver_answers():
            if time.monotonic() >= deadline:
                log.info("no fallback: the TV didn't answer within %g s", FALLBACK_WAIT)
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
        if self.appletv:
            if appletv_power(self.args.dir, self.host, self.key) == "off":
                log.info("no fallback: the Apple TV is off")
                return False
            return True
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
    p.add_argument("--steps", default="airplay", help="pairings in order: airplay, companion (comma-separated)")
    p = commands.add_parser("atv")
    p.add_argument("host")
    p.add_argument("key")
    p.add_argument("--label", default="the Apple TV", help="the TV's name, for messages")
    p.add_argument("--bundle", default=None, help="bloomberg: the app's bundle id, if known")
    p.add_argument("--wait", type=float, default=8.0, help="bloomberg: s for MRP to show it playing")
    p.add_argument("--retry", type=float, default=8.0, help="bloomberg: s more after the key recipe")
    p.add_argument("--keys", default="select", help="bloomberg: key recipe when it isn't playing")
    p.add_argument("--no-wake", action="store_true", help="bloomberg: an Apple TV that is off is an error")
    p.add_argument("action", choices=sorted(ATV_ACTIONS))
    p.add_argument("names", nargs="*", help="keys: the keys to press")
    p = commands.add_parser("cast")
    p.add_argument("host")
    p.add_argument("key")
    p.add_argument("url")
    p.add_argument("--tv", default=None, help="tv's id for this TV (written to cast.json)")
    p.add_argument("--feed", default=None, choices=("plus", "full"),
                   help="tv's name for URL's feed (written to cast.json with the url)")
    p.add_argument("--serial", default=None, help="Roku serial: enables the app fallback")
    p.add_argument("--stop-file", default=None, help="`tv off` touches it: no fallback after")
    p.add_argument("--tv-cmd", default=None, help="JSON argv prefix that runs tv (for the fallback)")
    p.add_argument("--appletv", action="store_true", help="the receiver is an Apple TV")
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
    if args.cmd == "atv":
        return asyncio.run(atv_command(args))
    log.info("cast %s %s pid %d", args.host, args.key, os.getpid())
    return asyncio.run(cast(args))


if __name__ == "__main__":
    sys.exit(main())

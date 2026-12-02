# AirPlay casting for the TV Picker — shared spec (backend + picker)

## Goal
Bloomberg TV Live on any AirPlay **TV** on the network, by handing the receiver the public HLS
URL (AirPlay video v2: the receiver fetches the stream itself; nothing renders on the Mac).
On a Roku that also takes AirPlay: **AirPlay first, Roku Bloomberg app as fallback** (cast fails,
cast drops, or the Mac is about to sleep → switch the TV to the Roku app so it keeps playing).
List **TVs only** (hide Macs/iPhones/iPads/speakers).

Stream URL: `https://www.bloomberg.com/media-manifest/streams/us.m3u8` (public, no DRM, 720p).

## Proven on hardware (Beta Theta TV, TCL Roku, 192.168.3.19, AirPlay deviceid 10:21:23:9B:80:55)
Prototype: `scratchpad/airplay/cast2.py` (pair: `pair.py`). It works: TV's ECP
`/query/media-player` shows `<player state="play">` with plugin id 586995 ("AirPlay"),
position advancing, held >3 min, ~0% CPU on the Mac.
- Pairing: pyatv `pyatv.pair(conf, Protocol.AirPlay)` → `begin()` (TV shows a 4-digit PIN) →
  `pin(n)` → `finish()` → `service.credentials` (string; store 0600). PIN is tied to the
  live pairing session, so begin and finish must happen in ONE process.
- Casting: pyatv's own `play_url` (video v1 `/play`) gets **404** from Roku/LG/Samsung
  (they only advertise SupportsAirPlayVideoV2, feature bit 49). What works = castor's video v2:
  `_setup_base` (pair-verify, session SETUP w/ NTP timing, event channel) → feedback loop →
  RECORD → SETUP `{"streams":[{"type":130,"controlType":1,"channelID":"<DEVICEID UPPER>-RCS-2",
  "clientUUID":<uuid>,"clientTypeUUID":"A6B27562-B43A-4F2D-B75F-82391E250194"}]}` → streamID →
  `POST /command` (header `X-Apple-StreamID: <id>`, content-type application/x-apple-binary-plist,
  body = bplist `{"params":{"data": bplist(command)}}`) for `insertPlayQueueItem` (item with
  `mediaType: "streaming"`), `setProperty actionAtItemEnd 1`, `setRate 1.0`. All 200.
  `setRate 0.0` = pause. The session lives as long as the connection + feedback; closing the
  connection stops playback.
- Gotchas: pyatv 0.18.0 needs `srptools==1.0.1` (2.x breaks pairing: SRPClientSession
  signature). `atvremote` CLI is broken on Python 3.15 (get_event_loop); use `asyncio.run`.
  Pinned working set: pyatv==0.18.0, srptools==1.0.1 (others float: aiohttp 3.14.5,
  cryptography 50.0.2, protobuf 7.36.2, zeroconf 0.154.0), Python /opt/homebrew/bin/python3 (3.15.2).
- Video bits: bit 0 = video v1, bit 49 = video v2. A target is castable if either is set.
  Features TXT may be unpadded (`0x7F8AD0,0x38BCF46`): parse as lo,hi words; value = hi<<32|lo.
  This Roku: v2 only. Prefer v2 (castor flow) whenever bit 49 is set; v1 (pyatv play_url) only
  if bit 0 set and bit 49 not.

## Files (chezmoi source: ~/.local/share/chezmoi)
Backend agent owns:
- `dot_local/bin/executable_tv` (the `tv` CLI, stdlib Python)
- NEW `dot_config/tv/airplay/airplay.py` (helper run inside the venv; deployed ~/.config/tv/airplay/airplay.py)
- NEW `dot_config/tv/airplay/requirements.txt`
- NEW `.chezmoiscripts/run_onchange_after_tv-airplay-venv.sh.tmpl` (creates/updates
  `~/.local/share/tv/airplay-venv` from requirements.txt; hash line on requirements.txt;
  idempotent; quiet; never fails chezmoi apply hard — print a warning instead)
Picker agent owns: `dot_config/tv/picker/*.swift`, `tests/ModelTests.swift`, `fixtures/*`.

## Backend interface (what the picker consumes) — JSON via `tv --json …`
### discover
Each TV dict gains:
- Roku that is also an AirPlay target (match by IP): `"airplay": {"id": "<deviceid>", "paired": bool}`.
- Pure AirPlay TV (not a Roku/Fire TV we already list): a new entry
  `{"id": "ap-<deviceid lower, no colons>", "kind": "airplay", "name", "model", "host",
    "power": null, "online": true, "paired": bool, "needs": "pair" | null, "last_used": bool}`.
  `needs: "pair"` when the receiver requires pairing and we have no credentials.
- TVs only: drop targets whose model starts with Mac, iMac, MacBook, iPhone, iPad or
  AudioAccessory (Mac model ids look like "MacBookAir10,1", "Mac14,2"). KEEP AppleTV (a TV box).
  Drop non-video targets (neither bit 0 nor bit 49).
- Discovery must not slow `tv discover` noticeably: scan AirPlay in parallel with SSDP (mDNS
  `_airplay._tcp` via the helper or dns-sd), ~3 s cap. If the venv is missing, skip AirPlay
  silently (no error), so everything else works exactly as before.
### pair (`tv --json --tv X pair` / `pair --pin N`)
For kind airplay AND for a Roku with an `airplay` block: same two-step contract as Fire TV:
- `pair` → starts a detached pairing helper that calls begin() (PIN appears on the TV) and waits
  (≤120 s) for the PIN via a file under `~/.local/state/tv/airplay/` (0700 dir) → returns
  `{"ok":true,"pin_shown":true}`.
- `pair --pin N` → hands the PIN to the waiting helper, waits for its result →
  `{"ok":true,"paired":true}` or error code `bad_pin` (helper ended / no pairing in progress →
  error code `pair_expired`, message tells to ask for a new PIN).
- Credentials: `~/.local/state/tv/airplay/<deviceid>.cred`, 0600. Never print them; never log them.
### b (Bloomberg) — `tv --json --tv X b`
- Roku with `airplay.paired`: cast via AirPlay (detached cast daemon, see below); verify via ECP
  media-player: plugin id 586995 and state play within ~10 s → `{"ok":true,"live":true,"via":"airplay"}`.
  If the cast fails at any step → run the existing app preset →
  `{"ok":true,"live":…,"via":"app","fallback":true}`.
- Roku without paired AirPlay: unchanged app preset, `"via":"app"`.
- Pure AirPlay TV, paired: cast; success once the daemon's queue commands all returned 200 and
  it has seen no error for ~3 s (or a playbackState "playing" event if available) →
  `{"ok":true,"live":null,"via":"airplay"}` (live unverifiable). Unpaired → error code
  `pair_required` (same as Fire TV; the picker then shows its PIN card).
- Session record gains `"via": "airplay"|"app"`, `"cast_pid"` (int) for airplay.
### cast daemon (`airplay.py cast …`, spawned detached by `tv`)
- Holds the AirPlay session; writes `~/.local/state/tv/airplay/<deviceid>.cast.json`
  `{pid, tv, started, state: "starting"|"playing"|"paused"|"ended"|"failed", error?}`.
- Prevents idle sleep while alive: spawn `/usr/bin/caffeinate -i -w <own pid>`.
- Control: SIGTERM = stop (close connection; TV leaves AirPlay). SIGUSR1/SIGUSR2 = pause/play
  (setRate 0/1) — or a small unix socket; your choice, document it.
- Session lost unexpectedly (event channel closed / feedback fails 3× / connection error) and
  the target is a Roku and not stopping on purpose → run the app fallback itself
  (`tv --tv <serial> b --app-only` or equivalent internal call) and mark the session via app.
- One cast per TV: starting a new one stops the old one first.
### handoff — `tv --json handoff`
For the network session if it is `via: airplay` on a Roku: switch to the Roku app preset now
(launch the app — it replaces the AirPlay player — tell the daemon to exit WITHOUT its own
fallback, finish the preset keys) → `{"ok":true,"via":"app"}`; otherwise `{"ok":true,"noop":true}`.
Must be fast to *start* the switch (the picker calls it when the Mac is about to sleep).
### session — `tv --json session`
- airplay session on a Roku: kept while the TV's active app is 586995 (AirPlay) and the cast
  daemon is alive; status from ECP media-player (play/pause); `live: true` while playing.
  If the active app became Bloomberg (54000) (handoff/fallback happened), keep the session as
  `via: app` (the existing app logic).
- pure AirPlay session: from the daemon's cast.json: playing/paused → status; daemon dead →
  ended; `live: null`.
### off / remote
- `off`: stop the cast daemon (SIGTERM) first, then as before (Roku PowerOff). Pure AirPlay:
  stop the cast only (no power) → `{"ok":true}`.
- vol/mute/play on a Roku: unchanged (ECP works during AirPlay). `play` on a pure AirPlay
  session: toggle via the daemon. vol/mute on pure AirPlay: error code `unsupported`
  (message: "Volume isn't available over AirPlay on <name>").
### availability
`tv airplay` prints whether the venv is ready + paired targets; `tv airplay setup` builds the
venv by hand (same as the run_onchange script).

## Picker (Swift) behavior
- TV list: pure AirPlay TVs appear as rows (icon `airplayvideo`, subtitle "AirPlay"); a Roku with
  an `airplay` block shows a small "AirPlay" mark (paired) or nothing.
- Unpaired AirPlay TVs (`needs: "pair"`): like unpaired Fire TVs — never the default, never
  auto-paired; picking one asks for its PIN with the existing pairing card (title "Pair AirPlay
  TV"). `pair_required` from a start → pairing card, then start again after pairing.
- A Roku with `airplay.paired == false`: key **A** on its row (and a small button) pairs its
  AirPlay for instant starts (same card). Picking it still starts Bloomberg via the app.
- Now playing: show "via AirPlay" / "via Roku app" (and "switched to Roku app" after a
  fallback/handoff). For pure AirPlay: volume/mute buttons disabled (no level meter), power
  button becomes "Stop" (stops the cast; no confirm needed), play/pause works.
- Sleep handoff: the resident app registers for system sleep (IOKit `IORegisterForSystemPower`);
  on kIOMessageSystemWillSleep with an AirPlay-on-Roku session: run `tv --json handoff`, delay
  the sleep until it returns or ~20 s pass, then `IOAllowPowerChange`. On
  kIOMessageCanSystemSleep just allow. Must never block sleep indefinitely.

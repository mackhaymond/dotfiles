#!/opt/homebrew/bin/python3
"""sports.py — what's on in sports right now, from ESPN's public JSON (stdlib only, prototype).

  sports.py now [--league nba,nfl,...]        flat list of today's games (live first)
  sports.py browse [--query q] [--league ...] tv-picker "browse 34376" payload (sections)
  sports.py search <q>                        {"query","sections":[games]} matching team/league names
  sports.py play espn:<eventId|airingId> [--tv IP] [--send]
                                              resolve the play plan; --send launches it on the TV
  sports.py leagues                           the league keys

Sources (no key needed):
  scoreboard  https://site.api.espn.com/apis/site/v2/sports/<sport>/<league>/scoreboard
  watch       https://watch.product.api.espn.com/api/product/v3/watchespn/web/home
              (live/upcoming ESPN airings: airing UUID, ESPN eventId, network, auth type)
Cache: $SPORTS_CACHE (default ~/.cache/tv/sports) — scoreboards 30 s, watch 60 s.
"""
import json
import os
import re
import sys
import time
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
from pathlib import Path

ESPN_APP = "34376"
CACHE = Path(os.environ.get("SPORTS_CACHE") or Path.home() / ".cache/tv/sports")
UA = {"User-Agent": "Mozilla/5.0 (tv-picker)"}
SCOREBOARD = "https://site.api.espn.com/apis/site/v2/sports/{}/scoreboard"
WATCH = ("https://watch.product.api.espn.com/api/product/v3/watchespn/web/home"
         "?lang=en&features=pbov7&countryCode=US&tz=America/Los_Angeles")
# key -> (path, label). Order = section order in browse.
LEAGUES = {
    "nfl": ("football/nfl", "NFL"),
    "nba": ("basketball/nba", "NBA"),
    "cfb": ("football/college-football", "College Football"),
    "mcbb": ("basketball/mens-college-basketball", "Men's College Basketball"),
    "wcbb": ("basketball/womens-college-basketball", "Women's College Basketball"),
    "nhl": ("hockey/nhl", "NHL"),
    "mlb": ("baseball/mlb", "MLB"),
    "wnba": ("basketball/wnba", "WNBA"),
    "epl": ("soccer/eng.1", "Premier League"),
    "ucl": ("soccer/uefa.champions", "Champions League"),
    "mls": ("soccer/usa.1", "MLS"),
}
# Broadcast name (ESPN's media.shortName / broadcasts[].names) -> Roku app that carries it on
# the house TV. ESPN-family networks need the ESPN app signed in (TV provider or ESPN Unlimited);
# ESPN+ needs ESPN+ (or the Disney+ bundle). Broadcast nets (ABC/CBS/NBC/FOX) could also be the
# Live TV tuner (tvinput.dtv) once an antenna channel scan exists — /query/tv-channels is empty now.
NETWORK_APP = {
    "ESPN": ESPN_APP, "ESPN2": ESPN_APP, "ESPNU": ESPN_APP, "ESPNEWS": ESPN_APP, "ESPN+": ESPN_APP,
    "ESPN Unlimited": ESPN_APP, "ABC": ESPN_APP, "SEC Network": ESPN_APP, "SECN": ESPN_APP,
    "ACC Network": ESPN_APP, "ACCN": ESPN_APP, "ESPN Deportes": ESPN_APP, "ESPN3": ESPN_APP,
    "LHN": ESPN_APP, "CBS": "619667", "Paramount+": None, "Netflix": "12", "Prime Video": "13",
    "Apple TV": "551012", "MLS Season Pass": "551012", "Disney+": "291097", "Hulu": "2285",
    "TNT": "61322", "TBS": "61322", "truTV": "61322", "HBO Max": "61322", "Max": "61322",
}
OTA = {"ABC", "CBS", "NBC", "FOX", "Fox", "CW", "The CW", "PBS"}


def fetch(url, ttl):
    """GET JSON with a small file cache; returns (data, seconds, cached)."""
    key = CACHE / (re.sub(r"[^A-Za-z0-9]+", "_", url)[-150:] + ".json")
    try:
        if time.time() - key.stat().st_mtime < ttl:
            return json.loads(key.read_text()), 0.0, True
    except (OSError, ValueError):
        pass
    t = time.monotonic()
    with urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=6) as r:
        raw = r.read()
    data = json.loads(raw)
    try:
        CACHE.mkdir(parents=True, exist_ok=True)
        tmp = key.with_suffix(".tmp")
        tmp.write_bytes(raw)
        tmp.replace(key)
    except OSError:
        pass
    return data, time.monotonic() - t, False


def local_time(iso):
    try:
        dt = datetime.fromisoformat(iso.replace("Z", "+00:00")).astimezone()
    except (ValueError, AttributeError):
        return None, None
    today = datetime.now().astimezone().date()
    clock = dt.strftime("%-I:%M %p")
    if dt.date() != today:
        clock = dt.strftime("%a %-m/%-d ") + clock
    return dt, clock


def networks(comp):
    """Ordered unique network names: national TV first, then national streaming, then local."""
    seen, ranked = [], []
    for g in comp.get("geoBroadcasts") or []:
        name = (g.get("media") or {}).get("shortName")
        national = (g.get("market") or {}).get("type") == "National"
        tv = (g.get("type") or {}).get("shortName", "").upper() == "TV"
        if name:
            ranked.append((0 if national and tv else 1 if national else 2, name))
    for b in comp.get("broadcasts") or []:
        for name in b.get("names") or []:
            ranked.append((0 if b.get("market") == "national" else 2, name))
    for _, name in sorted(ranked, key=lambda x: x[0]):
        if name not in seen:
            seen.append(name)
    return seen


def watch_index():
    """eventId -> best live/upcoming ESPN airing, plus the 'on ESPN now' listings."""
    try:
        data, secs, _ = fetch(WATCH, 60)
    except Exception:  # noqa: BLE001 — the scoreboard still works without it
        return {}, [], None
    by_event, now = {}, []
    for bucket in (data.get("page") or {}).get("buckets") or []:
        for c in bucket.get("contents") or []:
            if c.get("type") != "listing" or c.get("status") not in ("live", "upcoming"):
                continue
            streams = c.get("streams") or [{}]
            s = streams[0]
            src = s.get("source") or {}
            air = {"airing": c["id"], "status": c["status"], "name": c.get("name"),
                   "network": src.get("name"), "network_id": src.get("id"),
                   "auth": s.get("authTypes") or [], "packages": s.get("packages") or [],
                   "web": (s.get("links") or {}).get("web"), "image": c.get("imageHref"),
                   "subtitle": c.get("subtitle"), "start": c.get("utc")}
            ev = c.get("eventId")
            if ev and (str(ev) not in by_event or src.get("type") == "linear"):
                by_event[str(ev)] = air
            if c["status"] == "live" and air not in now:
                now.append(air)
    return by_event, now, secs


def game_item(league_key, event, airings):
    comp = (event.get("competitions") or [{}])[0]
    st = (event.get("status") or comp.get("status") or {}).get("type") or {}
    state = st.get("state")  # pre | in | post
    teams = {c.get("homeAway"): c for c in comp.get("competitors") or []}
    away, home = teams.get("away") or {}, teams.get("home") or {}
    name = lambda c: ((c.get("team") or {}).get("shortDisplayName")
                      or (c.get("team") or {}).get("displayName") or "?")
    sep = "vs" if comp.get("neutralSite") else "@"
    title = f"{name(away)} {sep} {name(home)}" if away and home else event.get("name")
    nets = networks(comp)
    net = nets[0] if nets else None
    dt, clock = local_time(event.get("date"))
    score = f"{away.get('score', '')}–{home.get('score', '')}" if state in ("in", "post") else None
    if state == "in":
        sub = [st.get("shortDetail") or "Live", score, net]
    elif state == "post":
        sub = [st.get("shortDetail") or "Final", score]
    else:
        sub = [clock if st.get("name") == "STATUS_SCHEDULED" else st.get("shortDetail"), net]
    air = airings.get(str(event.get("id")))
    app = NETWORK_APP.get(net) if net else None
    if air:
        app = ESPN_APP
    watch = {"app": app, "network": net, "networks": nets}
    if air:
        watch.update(contentId=air["airing"], mediaType="live", auth=air["auth"],
                     web=air["web"])
    if net in OTA:
        watch["ota"] = True  # also on the Live TV tuner once channels are scanned
    logo = (home.get("team") or {}).get("logo") or (away.get("team") or {}).get("logo")
    return {
        "id": f"espn:{event.get('id')}",
        "title": title,
        "subtitle": " · ".join(x for x in sub if x),
        "badge": "LIVE" if state == "in" else None,
        "thumb": logo if logo and logo.startswith("https://") else None,
        "kind": "game",
        "play": bool(app) and state != "post",
        # extras (UI may ignore)
        "league": league_key, "state": state, "live": state == "in",
        "start": dt.isoformat() if dt else None, "network": net,
        "teams": [name(away), name(home)], "watch": watch,
    }


def scoreboards(keys):
    def one(k):
        try:
            data, secs, cached = fetch(SCOREBOARD.format(LEAGUES[k][0]), 30)
            return k, data, secs, cached, None
        except Exception as e:  # noqa: BLE001
            return k, {}, None, False, str(e)
    with ThreadPoolExecutor(max_workers=12) as pool:
        watch = pool.submit(watch_index)
        boards = list(pool.map(one, keys))
        airings, on_now, wsecs = watch.result()
    return boards, airings, on_now, wsecs


ORDER = {"in": 0, "pre": 1, "post": 2}


def collect(keys):
    boards, airings, on_now, wsecs = scoreboards(keys)
    by_league, errors, timing = {}, {}, {"watch": wsecs}
    for k, data, secs, cached, err in boards:
        timing[k] = "cache" if cached else secs
        if err:
            errors[k] = err
        items = [game_item(k, e, airings) for e in data.get("events") or []]
        items.sort(key=lambda i: (ORDER.get(i["state"], 3), i["start"] or ""))
        by_league[k] = items
    return by_league, on_now, errors, timing


def league_keys(arg):
    if not arg:
        return list(LEAGUES)
    keys = [k.strip().lower() for k in arg.split(",") if k.strip()]
    bad = [k for k in keys if k not in LEAGUES]
    if bad:
        raise SystemExit(json.dumps({"ok": False, "error": f"unknown league {bad} (have {list(LEAGUES)})"}))
    return keys


def matches(item, q):
    words = q.lower().split()
    hay = " ".join([item["title"], LEAGUES[item["league"]][1], item["league"],
                    " ".join(item["watch"]["networks"])]).lower()
    return all(w in hay for w in words)


def channel_item(air):
    return {"id": f"espn:{air['airing']}", "title": air["name"],
            "subtitle": air["subtitle"] or air["network"], "badge": "LIVE",
            "thumb": air["image"], "kind": "channel", "play": True,
            "network": air["network"],
            "watch": {"app": ESPN_APP, "contentId": air["airing"], "mediaType": "live",
                      "auth": air["auth"], "web": air["web"]}}


def browse(keys, query=None):
    by_league, on_now, errors, timing = collect(keys)
    games = [i for k in keys for i in by_league[k]]
    if query:
        games = [i for i in games if matches(i, query)]
    sections = []
    live = [i for i in games if i["live"]]
    if live:
        sections.append({"id": "live", "title": "Live now", "layout": "rows", "items": live})
    if not query:
        # Networks/shows live on ESPN right now (not tied to a scoreboard game), linear first.
        linear = [a for a in on_now if a["network_id"] and a["network_id"] not in ("ESPN_DTC",)]
        rest = [a for a in on_now if a not in linear]
        events = {i["watch"].get("contentId") for i in games}
        chans = [channel_item(a) for a in linear + rest if a["airing"] not in events][:12]
        if chans:
            sections.append({"id": "on-espn", "title": "On ESPN now", "layout": "rows", "items": chans})
    for k in keys:
        rest = [i for i in by_league[k] if not i["live"] and i in games]
        if rest:
            sections.append({"id": k, "title": LEAGUES[k][1], "layout": "rows", "items": rest})
    sections.append({"id": "open", "title": "ESPN app", "layout": "rows", "items": [
        {"id": "app:34376", "title": "Open ESPN", "subtitle": None, "badge": None, "thumb": None,
         "kind": "app", "play": True}]})
    return {"app": {"id": ESPN_APP, "name": "ESPN"}, "sections": sections,
            "search_placeholder": "Search teams…", "errors": errors or None, "timing": timing}


def search(q):
    keys = list(LEAGUES)
    by_league, _, errors, _ = collect(keys)
    items = [i for k in keys for i in by_league[k] if matches(i, q)]
    items.sort(key=lambda i: (ORDER.get(i["state"], 3), i["start"] or ""))
    return {"query": q, "sections": [{"id": "games", "title": "Games", "source_app": ESPN_APP,
                                      "items": items}]}


def plan(target):
    """What `tv play espn:<id>` would do. Verified on the house TV (2026-12-01): ESPN deep links
    (cold launch and warm /input, contentId = airing UUID / event id, mediaType live|sportsEvent|
    shortFormVideo) never started playback — the app opens on its home screen. So the plan is:
    deep link anyway (harmless; starts playback if/when the app is signed in and honours it),
    then fall back to "app opened"."""
    ident = target.removeprefix("espn:")
    by_league, on_now, _, _ = collect(list(LEAGUES))
    item = next((i for k in by_league for i in by_league[k] if i["id"] == f"espn:{ident}"), None)
    if not item:
        air = next((a for a in on_now if a["airing"] == ident), None)
        item = channel_item(air) if air else None
    if not item:
        return {"ok": False, "error": f"no game or ESPN airing '{target}' today"}
    w = item["watch"]
    app = w.get("app")
    if not app:
        return {"ok": False, "error": f"{item['title']} is on {item.get('network') or 'an unknown network'}, "
                                      "which has no app on this TV", "item": item}
    params = {"contentId": w["contentId"], "mediaType": "live"} if w.get("contentId") and app == ESPN_APP else {}
    return {"ok": True, "item": item, "launch": {"app": app, "params": params},
            "expect": "app home (deep link not honoured on the house TV); pick the game on screen"}


def send(host, p):
    q = urllib.parse.urlencode(p["launch"]["params"])
    url = f"http://{host}:8060/launch/{p['launch']['app']}" + (f"?{q}" if q else "")
    urllib.request.urlopen(urllib.request.Request(url, data=b"", method="POST"), timeout=5).read()
    deadline, live = time.monotonic() + 15, False
    while time.monotonic() < deadline:
        time.sleep(1)
        x = urllib.request.urlopen(f"http://{host}:8060/query/media-player", timeout=3).read().decode()
        if 'state="play"' in x and f'id="{p["launch"]["app"]}"' in x:
            live = "<is_live blocked=\"false\">true" in x
            return {**p, "playing": True, "live": live}
    return {**p, "playing": False, "live": False, "fallback": "opened the app"}


def main(argv):
    cmd, args = (argv[0] if argv else "now"), argv[1:]
    opt = lambda name: args[args.index(name) + 1] if name in args and args.index(name) + 1 < len(args) else None
    t = time.monotonic()
    if cmd == "now":
        by_league, _, errors, timing = collect(league_keys(opt("--league")))
        items = sorted((i for v in by_league.values() for i in v),
                       key=lambda i: (ORDER.get(i["state"], 3), i["start"] or ""))
        out = {"items": items, "errors": errors or None, "timing": timing}
    elif cmd == "browse":
        out = browse(league_keys(opt("--league")), opt("--query"))
    elif cmd == "search":
        q = " ".join(a for a in args if not a.startswith("--") and a != opt("--source"))
        out = search(q)
    elif cmd == "play":
        if not args:
            raise SystemExit("usage: sports.py play espn:<id> [--tv IP] [--send]")
        out = plan(args[0])
        if out.get("ok") and "--send" in args:
            out = send(opt("--tv") or "192.168.3.19", out)
    elif cmd == "leagues":
        out = {k: v[1] for k, v in LEAGUES.items()}
    else:
        raise SystemExit(__doc__)
    if isinstance(out, dict):
        out["elapsed_ms"] = round((time.monotonic() - t) * 1000)
    print(json.dumps(out, ensure_ascii=False))


if __name__ == "__main__":
    main(sys.argv[1:])

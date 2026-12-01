#!/opt/homebrew/bin/python3
"""yt — YouTube catalog for the TV Picker, stdlib only, no API key, no login.

  yt.py search <query> [--live]        search results (--live: only streams live now)
  yt.py live <@handle|UC…|url>         what the channel is streaming live right now
  yt.py channel <@handle|UC…|url> [--streams]   latest uploads (or the Live tab)
  yt.py resolve <@handle|url>          channel id of a handle
  yt.py browse [query]                 the picker's YouTube page (tv contract shape)
  yt.py tvsearch <query>               universal-search section (tv contract shape)
  yt.py play <tv-ip> yt:<id> [--live]  play on the Roku, verified

Output: {"ok":true,"items":[{id,title,channel,channel_id,live,upcoming,duration,
duration_text,views,published,thumb}]} on stdout; errors {"ok":false,"error":…}.

Source: YouTube's own web JSON API ("innertube", /youtubei/v1/*) with the public WEB
client context, the same requests youtube.com makes before you sign in. Two result
shapes are parsed: videoRenderer (search) and lockupViewModel (channel tabs, and
search too once YouTube rolls it there). Fragility: those shapes change a few times a
year; on a parse miss we return fewer items, never crash.
"""
import gzip
import json
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

API = "https://www.youtube.com/youtubei/v1/"
CLIENT = {"clientName": "WEB", "clientVersion": "2.20251120.01.00", "hl": "en", "gl": "US"}
HEADERS = {"Content-Type": "application/json", "Accept-Encoding": "gzip","User-Agent": "Mozilla/5.0 (Macintosh) tv-picker",
           "X-YouTube-Client-Name": "1", "X-YouTube-Client-Version": CLIENT["clientVersion"]}
TAB_VIDEOS = "EgZ2aWRlb3PyBgQKAjoA"
TAB_STREAMS = "EgdzdHJlYW1z8gYECgJ6AA=="
FILTER_LIVE = "EgJAAQ=="  # search filter: Live
TIMEOUT = 8


class YTError(Exception):
    pass


def call(endpoint, **body):
    data = json.dumps({"context": {"client": CLIENT}, **body}).encode()
    request = urllib.request.Request(API + endpoint + "?prettyPrint=false", data=data, headers=HEADERS)
    try:
        with urllib.request.urlopen(request, timeout=TIMEOUT) as response:
            body = response.read()
            if response.headers.get("Content-Encoding") == "gzip":
                body = gzip.decompress(body)
            return json.loads(body)
    except urllib.error.HTTPError as error:
        raise YTError(f"YouTube refused {endpoint} (HTTP {error.code})")
    except (urllib.error.URLError, OSError, ValueError) as error:
        raise YTError(f"YouTube unreachable ({getattr(error, 'reason', error)})")


SHELVES = ("shelfRenderer", "reelShelfRenderer", "horizontalCardListRenderer", "gridShelfViewModel",
           "richShelfRenderer", "secondarySearchContainerRenderer")


def walk(node, keys, skip=()):
    """Every dict under any of `keys`, depth-first in document order; `skip` subtrees ignored."""
    stack = [node]
    while stack:
        item = stack.pop()
        if isinstance(item, dict):
            for key in keys:
                if key in item:
                    yield key, item[key]
            stack.extend(reversed([v for k, v in item.items() if k not in keys and k not in skip]))
        elif isinstance(item, list):
            stack.extend(reversed(item))


def text(node):
    if not isinstance(node, dict):
        return None
    if "simpleText" in node:
        return node["simpleText"]
    if "runs" in node:
        return "".join(run.get("text", "") for run in node["runs"])
    return node.get("content")


def seconds(clock):
    if not clock or not re.fullmatch(r"\d+(:\d\d){0,2}", clock):
        return None
    total = 0
    for part in clock.split(":"):
        total = total * 60 + int(part)
    return total


def thumb(video_id):
    # Stable, needs no signature; hqdefault always exists (480x360, letterboxed 16:9).
    return f"https://i.ytimg.com/vi/{video_id}/hqdefault.jpg"


def from_renderer(v):
    """videoRenderer / gridVideoRenderer (search results)."""
    badges = json.dumps(v.get("badges", [])) + json.dumps(v.get("thumbnailOverlays", []))
    owner = v.get("ownerText") or v.get("shortBylineText") or {}
    channel_id = next((r.get("navigationEndpoint", {}).get("browseEndpoint", {}).get("browseId")
                       for r in owner.get("runs", [])), None)
    length = text(v.get("lengthText"))
    return {"id": v["videoId"], "title": text(v.get("title")), "channel": text(owner), "channel_id": channel_id,
            "live": "LIVE_NOW" in badges or '"style": "LIVE"' in badges,
            "upcoming": "upcomingEventData" in v,
            "duration": seconds(length), "duration_text": length,
            "views": text(v.get("viewCountText")), "published": text(v.get("publishedTimeText")),
            "thumb": thumb(v["videoId"])}


def from_lockup(v, channel=None, channel_id=None):
    """lockupViewModel (channel tabs; newer search)."""
    if v.get("contentType") != "LOCKUP_CONTENT_TYPE_VIDEO":
        return None
    image = v.get("contentImage", {}).get("thumbnailViewModel", {})
    badges = [b for _, b in walk(image.get("overlays", []), ("thumbnailBadgeViewModel",))]
    styles = {b.get("badgeStyle", "") for b in badges}
    length = next((b.get("text") for b in badges if seconds(b.get("text"))), None)
    meta = v.get("metadata", {}).get("lockupMetadataViewModel", {})
    parts = [text(p.get("text")) for row in meta.get("metadata", {}).get("contentMetadataViewModel", {})
             .get("metadataRows", []) for p in row.get("metadataParts", [])]
    parts = [p for p in parts if p]
    views = next((p for p in parts if re.search(r"view|watching|waiting", p)), None)
    published = next((p for p in parts if re.search(r"ago|Streamed|Premieres|Scheduled", p)), None)
    # In search lockups the first row is the channel name.
    if not channel and parts and parts[0] not in (views, published):
        channel = parts[0]
    video_id = v["contentId"]
    return {"id": video_id, "title": text(meta.get("title")), "channel": channel, "channel_id": channel_id,
            "live": any("LIVE" in s for s in styles), "upcoming": any("UPCOMING" in s for s in styles)
            or bool(published and re.match(r"Premieres|Scheduled", published)),
            "duration": seconds(length), "duration_text": length, "views": views, "published": published,
            "thumb": thumb(video_id)}


def items(data, channel=None, channel_id=None, limit=20, skip=()):
    """Search passes skip=SHELVES: the "Latest from <channel>" / "People also watched" /
    Shorts shelves would otherwise front-load one channel's uploads ahead of the results."""
    out, seen = [], set()
    for key, node in walk(data, ("videoRenderer", "lockupViewModel"), skip):
        try:
            item = from_lockup(node, channel, channel_id) if key == "lockupViewModel" else from_renderer(node)
        except (KeyError, TypeError, AttributeError):
            continue
        if item and item["id"] not in seen:
            seen.add(item["id"])
            out.append(item)
            if len(out) >= limit:
                break
    return out


def resolve(spec):
    """(channel_id, channel name) for @handle, UC… id, or a youtube.com channel URL."""
    spec = spec.strip()
    if re.fullmatch(r"UC[\w-]{22}", spec):
        return spec, None
    url = spec if spec.startswith("http") else "https://www.youtube.com/" + (spec if spec.startswith("@") else "@" + spec)
    try:
        endpoint = call("navigation/resolve_url", url=url).get("endpoint", {})
    except YTError as error:
        if "HTTP 404" in str(error):
            raise YTError(f"no YouTube channel at {spec}")
        raise
    browse_id = endpoint.get("browseEndpoint", {}).get("browseId")
    if not browse_id or not browse_id.startswith("UC"):
        raise YTError(f"no YouTube channel at {spec}")
    return browse_id, None


def channel_tab(spec, tab, limit=20):
    channel_id, _ = resolve(spec)
    data = call("browse", browseId=channel_id, params=tab)
    name = (data.get("metadata", {}).get("channelMetadataRenderer", {}).get("title")
            or text(data.get("header", {}).get("pageHeaderRenderer", {}).get("pageTitle")))
    return items(data, channel=name, channel_id=channel_id, limit=limit)


def search(query, live_only=False, limit=20):
    body = {"query": query}
    if live_only:
        body["params"] = FILTER_LIVE
    found = items(call("search", **body), limit=limit, skip=SHELVES)
    return [i for i in found if i["live"]] if live_only else found


# ---------------------------------------------------------------- tv contract shape

APP = {"id": "837", "name": "YouTube"}
PINNED = ["@markets"]  # channels whose live streams make "Live now" (config later)


def to_item(i):
    """Catalog item -> the picker's Item. Upcoming streams are dropped by callers (unplayable)."""
    when = i["views"] if i["live"] else " · ".join(p for p in (i["duration_text"], i["published"]) if p)
    return {"id": "yt:" + i["id"], "title": i["title"],
            "subtitle": " · ".join(p for p in (i["channel"], when) if p) or None,
            "badge": "LIVE" if i["live"] else None, "thumb": i["thumb"], "kind": "video", "play": True}


def playable(found):
    return [to_item(i) for i in found if not i["upcoming"]]


def browse(query=None, channels=PINNED):
    """The YouTube page: Live now (pinned channels' live streams), one row per pinned
    channel's latest uploads, and Results for a query. Requests run in parallel."""
    from concurrent.futures import ThreadPoolExecutor
    with ThreadPoolExecutor(max_workers=8) as pool:
        streams = {c: pool.submit(channel_tab, c, TAB_STREAMS) for c in channels}
        uploads = {c: pool.submit(channel_tab, c, TAB_VIDEOS, 12) for c in channels}
        results = pool.submit(search, query) if query else None
        sections = []
        live = [i for c in channels for i in safe(streams[c]) if i["live"]]
        if live:
            sections.append({"id": "live", "title": "Live now", "layout": "tiles", "items": playable(live)})
        if results:
            sections.append({"id": "results", "title": f"Results for “{query}”", "layout": "rows",
                             "items": playable(safe(results))})
        for c in channels:
            found = safe(uploads[c])
            if found:
                sections.append({"id": "channel:" + c, "title": found[0]["channel"] or c, "layout": "tiles",
                                 "items": playable(found)})
    return {"app": APP, "sections": sections, "search_placeholder": "Search YouTube"}


def safe(future):
    try:
        return future.result()
    except YTError:
        return []


def tv_search(query):
    return {"query": query, "sections": [{"id": "youtube", "title": "YouTube", "source_app": APP["id"],
                                          "items": playable(search(query))}]}


def title_of(video_id):
    """Title for the session record when only the id is known (oEmbed, ~0.2 s, no key)."""
    url = "https://www.youtube.com/oembed?format=json&url=" + urllib.parse.quote(
        f"https://www.youtube.com/watch?v={video_id}")
    try:
        with urllib.request.urlopen(url, timeout=4) as response:
            data = json.load(response)
        return data.get("title"), data.get("author_name")
    except (urllib.error.URLError, OSError, ValueError):
        return None, None


# ---------------------------------------------------------------- play on the TV (ECP)

def ecp(host, path, method="GET"):
    request = urllib.request.Request(f"http://{host}:8060/{path}", method=method,
                                     data=b"" if method == "POST" else None)
    with urllib.request.urlopen(request, timeout=5) as response:
        return response.read()


def ecp_state(host):
    import xml.etree.ElementTree as ET
    app = ET.fromstring(ecp(host, "query/active-app")).find("app")
    player = ET.fromstring(ecp(host, "query/media-player"))
    plugin = player.find("plugin")
    position = re.match(r"\d+", (player.findtext("position") or "").strip())
    return (app.get("id") if app is not None else None, player.get("state"),
            plugin.get("id") if plugin is not None else None, int(position.group()) if position else None)


def play(host, video_id, live=False):
    """Measured on the house TV (Roku YouTube 2.23): YouTube running -> /input/837 switches
    in ~2 s; not running -> /launch/837 starts playback directly in 9-13 s (no profile
    picker). Verified = media-player state play in plugin 837 with the position advancing,
    after a non-play state (so the previous video still playing doesn't count). The
    YouTube app never fills <is_live>, so "live" comes from the catalog, not the TV."""
    if not re.fullmatch(r"[\w-]{11}", video_id):
        raise YTError(f"not a YouTube video id: {video_id}")
    media = "live" if live else "video"
    warm = ecp_state(host)[0] == APP["id"]
    verb = "input" if warm else "launch"
    ecp(host, f"{verb}/837?contentId={video_id}&mediaType={media}", "POST")
    started, deadline = time.monotonic(), time.monotonic() + (10 if warm else 25)
    switched, first = False, None
    while time.monotonic() < deadline:
        time.sleep(0.3)
        try:
            app, state, plugin, position = ecp_state(host)
        except (urllib.error.URLError, OSError):
            continue
        if app != APP["id"]:
            continue
        if state != "play":
            switched, first = True, None
        elif switched and position is not None:
            if first is None:
                first = position
            elif position != first:
                return {"ok": True, "id": "yt:" + video_id, "via": verb, "live": live,
                        "seconds": round(time.monotonic() - started, 1)}
    raise YTError(f"YouTube didn't start yt:{video_id} within {round(deadline - started)} s")


def main(argv):
    if not argv:
        raise YTError(__doc__.strip())
    cmd, args = argv[0], argv[1:]
    flags = {a for a in args if a.startswith("--")}
    args = [a for a in args if not a.startswith("--")]
    started = time.monotonic()
    if cmd == "search" and args:
        result = search(" ".join(args), live_only="--live" in flags)
    elif cmd == "live" and args:
        result = [i for i in channel_tab(args[0], TAB_STREAMS) if i["live"]]
    elif cmd == "channel" and args:
        result = channel_tab(args[0], TAB_STREAMS if "--streams" in flags else TAB_VIDEOS)
    elif cmd == "resolve" and args:
        return {"ok": True, "channel_id": resolve(args[0])[0]}
    elif cmd == "browse":  # tv --json browse 837 [--query q]
        query = " ".join(args) or None
        return dict(browse(query), elapsed=round(time.monotonic() - started, 2))
    elif cmd == "tvsearch" and args:  # tv --json search <q> --source youtube
        return dict(tv_search(" ".join(args)), elapsed=round(time.monotonic() - started, 2))
    elif cmd == "play" and len(args) == 2:  # tv --json play yt:<id>   (args: <tv-ip> yt:<id>)
        video_id = args[1].removeprefix("yt:")
        result = play(args[0], video_id, live="--live" in flags)
        result["title"], result["channel"] = title_of(video_id)
        return result
    else:
        raise YTError(__doc__.strip())
    return {"ok": True, "elapsed": round(time.monotonic() - started, 2), "items": result}


if __name__ == "__main__":
    try:
        out = main(sys.argv[1:])
    except YTError as error:
        out = {"ok": False, "error": str(error)}
    print(json.dumps(out, ensure_ascii=False, indent=None if "--compact" in sys.argv else 1))
    sys.exit(0 if out.get("ok") else 1)

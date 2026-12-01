#!/opt/homebrew/bin/python3
"""tvstream.py — prototype of the `tv` streaming-catalog verbs, in the coordinator's contract.

  tvstream.py [--tv IP] browse <appId> [--query q]
  tvstream.py [--tv IP] search <q>
  tvstream.py [--tv IP] play title:<jwId> --app <appId> [--dry-run]
  tvstream.py [--tv IP] play roku-search:<q> [--dry-run]

Always JSON (the real `tv` would gate this behind --json). Catalog = JustWatch public GraphQL
(keyless, undocumented); deep links = the offer's deeplinkURL(platform: ROKU_OS).
"""
import json
import re
import sys
import time
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, __import__("os").path.dirname(__file__))
import stream  # noqa: E402  (gql, PKG_APP, WEB_ID, IMAGES)

TV = "192.168.3.19"
# Roku app id -> JustWatch package short names (for server-side filtering).
APP_PKGS = {"12": ["nfx", "nfa"], "61322": ["mxx"], "2285": ["hlu"], "291097": ["dnp"], "13": ["amp"],
            "551012": ["atp"], "41468": ["tbv"], "31440": ["pmp"]}
NAMES = {"12": "Netflix", "61322": "HBO Max", "2285": "Hulu", "291097": "Disney Plus", "13": "Prime Video",
         "551012": "Apple TV", "41468": "Tubi", "31440": "Paramount+", "619667": "CBS"}
# How `play` reaches content per app (filled in from the on-TV tests; see report):
#   "deeplink" = launch/<app>?contentId&mediaType verified to land on the title
#   "search"   = no usable deep link: Roku search/browse handoff
DEEPLINK_OK = {"12", "2285", "13", "41468", "551012"}
STREAMING = {"FLATRATE", "FREE", "ADS"}

FIELDS = """
  id objectType
  content(country: "US", language: "en") { title originalReleaseYear posterUrl(profile: S332, format: JPG) }
  offers(country: "US", platform: WEB, filter: {bestOnly: true}) {
    monetizationType standardWebURL deeplinkRoku: deeplinkURL(platform: ROKU_OS)
    package { shortName clearName } }
"""
LIST_Q = ("query L($f: TitleFilter!, $n: Int!, $sort: PopularTitlesSorting!) {"
          " popularTitles(country: US, filter: $f, first: $n, sortBy: $sort, sortRandomSeed: 0)"
          " { edges { node { ... on MovieOrShow {" + FIELDS + "} } } } }")
NODE_Q = "query N($id: ID!) { node(id: $id) { ... on MovieOrShow {" + FIELDS + "} } }"


def http(path, method="GET", timeout=4):
    req = urllib.request.Request(f"http://{TV}:8060/{path}", data=b"" if method == "POST" else None, method=method)
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return r.read().decode()


def installed():
    root = ET.fromstring(http("query/apps"))
    return {a.get("id"): (a.text or "").strip() for a in root.iter("app")}


def offers(node, apps):
    """[{app, name, contentId, mediaType}] — streaming offers whose Roku app is installed."""
    out, seen = [], set()
    for o in node.get("offers") or []:
        if o.get("monetizationType") not in STREAMING:
            continue  # never rent/buy from the picker
        link = o.get("deeplinkRoku")
        params, app = {}, None
        if link:
            path, _, qs = link.partition("?")
            app = path.rsplit("/", 1)[-1]
            params = {k.lower(): v for k, v in urllib.parse.parse_qsl(qs)}
        else:
            app = stream.PKG_APP.get(o["package"]["shortName"])
            for wapp, rx in stream.WEB_ID:
                m = rx.search(o.get("standardWebURL") or "") if app == wapp else None
                if m:
                    params = {"contentid": m.group(1)}
        if not app or app not in apps or app in seen:
            continue
        seen.add(app)
        out.append({"app": app, "name": apps[app] or NAMES.get(app), "contentId": params.get("contentid"),
                    "mediaType": params.get("mediatype")})
    return out


def to_item(node, apps):
    c = node.get("content") or {}
    kind = {"MOVIE": "Movie", "SHOW": "Series"}.get(node.get("objectType"), "")
    poster = c.get("posterUrl")
    provs = offers(node, apps)
    return {"id": f"title:{node['id']}", "title": c.get("title"),
            "subtitle": " · ".join(str(x) for x in (c.get("originalReleaseYear"), kind) if x),
            "badge": None,
            "thumb": stream.IMAGES + poster.replace("{profile}", "s332").replace("{format}", "jpg") if poster else None,
            "kind": "title", "providers": [{"app": p["app"], "name": p["name"]} for p in provs],
            "play": bool(provs)}


def search_item(q):
    return {"id": f"roku-search:{q}", "title": f"Search “{q}” on the TV", "subtitle": "Roku search",
            "badge": None, "thumb": None, "kind": "search", "providers": [], "play": True}


def titles(flt, apps, n=24, sort="POPULAR"):
    data = stream.gql({"f": flt, "n": n, "sort": sort}, LIST_Q)
    items = [to_item(e["node"], apps) for e in data["popularTitles"]["edges"] if e["node"]]
    return [i for i in items if i["providers"]]


def browse(app, query=None):
    with ThreadPoolExecutor(3) as ex:
        apps_f = ex.submit(installed)
        apps = apps_f.result()
        name = apps.get(app) or NAMES.get(app) or app
        pkgs = APP_PKGS.get(app)
        base = {"packages": pkgs, "monetizationTypes": ["FLATRATE", "FREE", "ADS"]} if pkgs else None
        sections = []
        if base is None:
            pass  # no catalog for this app (CBS, Bloomberg, …): UI shows "Open app" only
        elif query:
            sections.append({"id": "results", "title": f"Results in {name}", "layout": "posters",
                             "items": titles(dict(base, searchQuery=query), apps)})
        else:
            shows = ex.submit(titles, dict(base, objectTypes=["SHOW"]), apps, 20, "TRENDING")
            movies = ex.submit(titles, dict(base, objectTypes=["MOVIE"]), apps, 20, "TRENDING")
            sections += [{"id": "shows", "title": f"Trending shows on {name}", "layout": "posters", "items": [
                dict(i, providers=[p for p in i["providers"] if p["app"] == app]) for i in shows.result()]},
                         {"id": "movies", "title": f"Trending movies on {name}", "layout": "posters", "items": [
                dict(i, providers=[p for p in i["providers"] if p["app"] == app]) for i in movies.result()]}]
        if query:
            sections.append({"id": "roku", "title": "On the TV", "layout": "list", "items": [search_item(query)]})
    return {"app": {"id": app, "name": name}, "sections": sections,
            "search_placeholder": f"Search {name}…", "catalog": bool(pkgs)}


def search(q):
    apps = installed()
    return {"query": q, "sections": [
        {"id": "titles", "title": "Shows & movies", "source_app": None, "items": titles({"searchQuery": q}, apps)},
        {"id": "roku", "title": "On the TV", "source_app": None, "items": [search_item(q)]}]}


def roku_search_path(title, kind=None, app=None, launch=False):
    p = {"keyword": title, "title": title}
    if kind:
        p["type"] = kind
    if app:
        p["provider-id"] = app
    if launch:
        p["launch"] = "true"
    return "search/browse?" + urllib.parse.urlencode(p)


def play(target, app=None, dry=False):
    if target.startswith("roku-search:"):
        path = roku_search_path(target.split(":", 1)[1])
        how = "roku-search"
    elif target.startswith("title:"):
        apps = installed()
        node = stream.gql({"id": target.split(":", 1)[1]}, NODE_Q)["node"]
        provs = offers(node, apps)
        pick = next((p for p in provs if p["app"] == app), None) if app else (provs[0] if provs else None)
        if app and not pick and app not in apps:
            raise ValueError(f"app {app} not installed")
        kind = {"MOVIE": "movie", "SHOW": "tv-show"}.get(node.get("objectType"))
        title = node["content"]["title"]
        app = app or (pick or {}).get("app")
        if pick and pick["contentId"] and app in DEEPLINK_OK:
            q = {"contentId": pick["contentId"]}
            if pick["mediaType"]:
                q["mediaType"] = pick["mediaType"]
            path, how = f"launch/{app}?" + urllib.parse.urlencode(q), "deeplink"
        elif app:
            path, how = roku_search_path(title, kind, app, launch=True), "roku-search-provider"
        else:
            path, how = roku_search_path(title, kind), "roku-search"
    else:
        raise ValueError("target must be title:<id> or roku-search:<q>")
    if not dry:
        http(path, "POST")
    return {"ok": True, "target": target, "app": app, "how": how, "ecp": "POST /" + path, "dry_run": dry}


def main(argv):
    global TV
    if argv[:1] == ["--tv"]:
        TV, argv = argv[1], argv[2:]
    t0 = time.monotonic()
    try:
        cmd, rest = argv[0], argv[1:]
        opt = lambda k: rest[rest.index(k) + 1] if k in rest else None  # noqa: E731
        if cmd == "browse":
            out = browse(rest[0], opt("--query"))
        elif cmd == "search":
            out = search(" ".join(w for w in rest if not w.startswith("--")))
        elif cmd == "play":
            out = play(rest[0], opt("--app"), "--dry-run" in rest)
        else:
            raise ValueError(f"unknown command {cmd}")
        out["ms"] = int((time.monotonic() - t0) * 1000)
    except Exception as e:  # noqa: BLE001
        out = {"ok": False, "error": f"{type(e).__name__}: {e}"}
    print(json.dumps(out, ensure_ascii=False))
    return 0 if out.get("ok", True) else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

#!/opt/homebrew/bin/python3
"""stream.py — prototype: "what's in this streaming app" catalog for the TV Picker.

  stream.py search <query> [--provider netflix|hbo|hulu|disney|prime|apple|tubi|cbs|<roku id>]
                           [--type movie|show] [--count N] [--country US] [--all-offers]
  stream.py popular --provider netflix [--type movie|show] [--count N]
  stream.py providers                 JustWatch packages that map to a Roku app (US)

Source: JustWatch's public (undocumented, keyless) GraphQL endpoint. Each offer
carries `deeplinkURL(platform: ROKU_OS)` = "launch/<rokuAppId>?contentID=...&mediaType=...",
which is exactly what the Roku ECP wants, so no per-app ID scraping is needed.

Output: JSON {"ok", "query", "ms", "items": [{id, title, year, type, poster, url,
  providers: [{app_id, name, monetization, contentId, mediaType, roku, url}]}]}
"""
import json
import re
import sys
import time
import urllib.parse
import urllib.request

ENDPOINT = "https://apis.justwatch.com/graphql"
IMAGES = "https://images.justwatch.com"
UA = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131 Safari/537.36"

# JustWatch package short names -> Roku app ids on the house TV. Roku ids in offers come
# from deeplinkRoku itself; this map is only for --provider filtering (JustWatch filters
# server-side by package short name).
PROVIDERS = {
    "netflix": ("nfx", "12"), "hbo": ("mxx", "61322"), "max": ("mxx", "61322"),
    "hulu": ("hlu", "2285"), "disney": ("dnp", "291097"), "prime": ("amp", "13"),
    "apple": ("atp", "551012"), "tubi": ("tbv", "41468"), "cbs": ("pmp", "31440"),
    "paramount": ("pmp", "31440"),
}

QUERY = """
query Search($filter: TitleFilter!, $country: Country!, $language: Language!, $first: Int!,
             $offerFilter: OfferFilter!, $popular: Boolean!) {
  search: popularTitles(country: $country, filter: $filter, first: $first, sortBy: POPULAR,
                        sortRandomSeed: 0) @skip(if: $popular) { edges { node { ...T } } }
  popular: popularTitles(country: $country, filter: $filter, first: $first, sortBy: TRENDING,
                         sortRandomSeed: 0) @include(if: $popular) { edges { node { ...T } } }
}
fragment T on MovieOrShow {
  id objectId objectType
  content(country: $country, language: $language) {
    title originalReleaseYear fullPath posterUrl(profile: S332, format: JPG)
    externalIds { imdbId tmdbId }
  }
  offers(country: $country, platform: WEB, filter: $offerFilter) {
    monetizationType presentationType standardWebURL
    deeplinkRoku: deeplinkURL(platform: ROKU_OS)
    package { packageId shortName clearName }
  }
}
"""


def gql(variables, query=QUERY, timeout=10):
    body = json.dumps({"query": query, "variables": variables}).encode()
    req = urllib.request.Request(ENDPOINT, data=body, method="POST", headers={
        "Content-Type": "application/json", "User-Agent": UA, "Origin": "https://www.justwatch.com",
        "Referer": "https://www.justwatch.com/"})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        data = json.load(r)
    if data.get("errors"):
        raise RuntimeError("; ".join(e.get("message", "?") for e in data["errors"]))
    return data["data"]


def parse_roku(link):
    """"launch/12?contentID=81..&mediaType=movie" -> (app_id, {params})."""
    if not link:
        return None, {}
    path, _, qs = link.partition("?")
    app = path.rsplit("/", 1)[-1]
    return app, dict(urllib.parse.parse_qsl(qs))


PKG_APP = {"nfx": "12", "nfa": "12", "mxx": "61322", "hlu": "2285", "dnp": "291097", "amp": "13",
           "atp": "551012", "tbv": "41468", "pmp": "31440"}  # pmp's Roku app is Paramount+, not CBS
WEB_ID = [  # JustWatch gives no deeplinkRoku for these; pull an id out of the web URL instead
    ("291097", re.compile(r"disneyplus\.com/(?:[a-z-]+/)?(?:browse/entity-|video/)([0-9a-f-]{36})")),
    ("61322", re.compile(r"(?:hbomax|max)\.com/.*?([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})")),
]


def item(node, want_app=None, all_offers=False):
    c = node.get("content") or {}
    providers, seen = [], set()
    for o in node.get("offers") or []:
        app, params = parse_roku(o.get("deeplinkRoku"))
        params = {k.lower(): v for k, v in params.items()}
        source = "justwatch-roku" if app else None
        if not app:
            app = PKG_APP.get(o["package"]["shortName"])
            for wid_app, rx in WEB_ID:
                m = rx.search(o.get("standardWebURL") or "") if app == wid_app else None
                if m:
                    params, source = {"contentid": m.group(1)}, "web-url"
        if not app:
            continue
        if not all_offers and o.get("monetizationType") not in ("FLATRATE", "FREE", "ADS"):
            continue  # skip rent/buy: never start purchases from the picker
        if want_app and app != want_app:
            continue
        if app in seen:
            continue
        seen.add(app)
        providers.append({"app_id": app, "name": o["package"]["clearName"],
                          "package": o["package"]["shortName"], "monetization": o.get("monetizationType"),
                          "contentId": params.get("contentid"), "mediaType": params.get("mediatype"),
                          "source": source, "roku": o.get("deeplinkRoku"), "url": o.get("standardWebURL")})
    poster = c.get("posterUrl")
    return {"id": node.get("id"), "title": c.get("title"), "year": c.get("originalReleaseYear"),
            "type": {"MOVIE": "movie", "SHOW": "show"}.get(node.get("objectType"), node.get("objectType")),
            "poster": IMAGES + poster.replace("{profile}", "s332").replace("{format}", "jpg") if poster else None,
            "url": "https://www.justwatch.com" + c["fullPath"] if c.get("fullPath") else None,
            "imdb": (c.get("externalIds") or {}).get("imdbId"), "providers": providers}


def run(mode, query, provider=None, kind=None, count=20, country="US", all_offers=False):
    pkg, app = PROVIDERS.get((provider or "").lower(), (None, provider)) if provider else (None, None)
    flt = {}
    if query:
        flt["searchQuery"] = query
    if pkg:
        flt["packages"] = [pkg]
        if not all_offers:
            flt["monetizationTypes"] = ["FLATRATE", "FREE", "ADS"]
    if kind:
        flt["objectTypes"] = [{"movie": "MOVIE", "show": "SHOW"}[kind]]
    t0 = time.monotonic()
    data = gql({"filter": flt, "country": country, "language": "en", "first": count,
                "offerFilter": {"bestOnly": True}, "popular": mode == "popular"})
    ms = int((time.monotonic() - t0) * 1000)
    edges = (data.get("popular") if mode == "popular" else data.get("search")) or {"edges": []}
    items = [item(e["node"], app, all_offers) for e in edges["edges"]]
    if app:
        items = [i for i in items if i["providers"]]
    return {"ok": True, "mode": mode, "query": query, "provider": provider, "app_id": app, "ms": ms,
            "items": items}


def main(argv):
    if not argv or argv[0] in ("-h", "--help"):
        print(__doc__.strip())
        return 0
    mode, rest = argv[0], argv[1:]
    opts, words = {}, []
    i = 0
    while i < len(rest):
        a = rest[i]
        if a in ("--provider", "--type", "--count", "--country"):
            opts[a[2:]] = rest[i + 1]
            i += 2
            continue
        if a == "--all-offers":
            opts["all_offers"] = True
        else:
            words.append(a)
        i += 1
    try:
        if mode == "providers":
            q = "query P($c: Country!){ packages(country:$c, platform: WEB){ packageId shortName clearName } }"
            pk = {p["shortName"]: p["clearName"] for p in gql({"c": opts.get("country", "US")}, q)["packages"]}
            out = {"ok": True, "providers": {k: {"package": v[0], "app_id": v[1], "name": pk.get(v[0])}
                                             for k, v in PROVIDERS.items()}}
        elif mode in ("search", "popular"):
            if mode == "search" and not words:
                raise ValueError("usage: stream.py search <query> [--provider p]")
            if mode == "popular" and not opts.get("provider"):
                raise ValueError("usage: stream.py popular --provider p")
            out = run(mode, " ".join(words) or None, opts.get("provider"), opts.get("type"),
                      int(opts.get("count", 20)), opts.get("country", "US"), opts.get("all_offers", False))
        else:
            raise ValueError(f"unknown mode {mode}")
    except Exception as e:  # noqa: BLE001 — JSON contract: always answer
        out = {"ok": False, "error": f"{type(e).__name__}: {e}"}
    print(json.dumps(out, ensure_ascii=False))
    return 0 if out.get("ok") else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

import json, sys, time, urllib.request

CTX = {"client": {"clientName": "WEB", "clientVersion": "2.20251120.01.00", "hl": "en", "gl": "US"}}


def call(endpoint, **body):
    data = json.dumps({"context": CTX, **body}).encode()
    req = urllib.request.Request(f"https://www.youtube.com/youtubei/v1/{endpoint}?prettyPrint=false", data=data,
                                 headers={"Content-Type": "application/json", "User-Agent": "Mozilla/5.0"})
    t = time.time()
    with urllib.request.urlopen(req, timeout=10) as r:
        out = json.load(r)
    print(endpoint, f"{time.time()-t:.2f}s", file=sys.stderr)
    return out


which = sys.argv[1]
if which == "search":
    out = call("search", query=sys.argv[2])
elif which == "resolve":
    out = call("navigation/resolve_url", url=sys.argv[2])
elif which == "browse":
    out = call("browse", browseId=sys.argv[2], params=sys.argv[3])
json.dump(out, open(sys.argv[-1], "w"), indent=1)
